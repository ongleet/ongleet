//! User-private single-instance and control socket. Registry operations run off GTK.
use crate::control::{
    client,
    protocol::{encode_response, Request, Response, RpcError, REQUEST_LIMIT, VERSION},
};
use crate::control_dispatch::{self, Effect};
use std::{
    io::Write,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
    time::Duration,
};
use tauri::Manager;

pub fn show(
    transport: &dyn crate::system::ControlTransport,
    path: &crate::system::ControlEndpoint,
) -> Result<(), String> {
    let response = client::call(transport, path, crate::control::protocol::Command::Show)
        .map_err(|e| e.message)?;
    if response.ok {
        Ok(())
    } else {
        Err(response
            .error
            .map(|e| e.message)
            .unwrap_or_else(|| "Activation failed".into()))
    }
}

/// Return the shell prompt while the explicitly launched desktop app runs.
/// Development builds and --foreground bypass this path in the caller.
pub fn detach_terminal_launch(
    system: &crate::system::SystemServices,
    socket: &crate::system::ControlEndpoint,
) -> Result<bool, String> {
    use std::time::Instant;
    if !system.processes.has_terminal() {
        return Ok(false);
    }
    let mut child = system
        .processes
        .spawn(
            crate::system::ProcessLaunch {
                executable: system.paths.executable()?,
                args: vec!["--foreground".into()],
                ..Default::default()
            },
            crate::system::ProcessMode::TerminalApplication,
        )
        .map_err(|e| format!("Cannot start application: {e}"))?
        .child;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if client::call_with_timeout(
            system.transport.as_ref(),
            socket,
            crate::control::protocol::Command::Status,
            Duration::from_secs(1),
        )
        .is_ok_and(|response| response.ok)
        {
            return Ok(true);
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return Err(format!("Application exited before becoming available: {status}. Run ongleet-gui --foreground for startup diagnostics."));
        }
        if Instant::now() >= deadline {
            return Err("Application startup exceeded 15 seconds; it may still start. Check ongleet app status before retrying.".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

// A slow request must not monopolize the control endpoint. Keep ownership of
// every worker until completion, including during application shutdown.
const CONTROL_WORKERS: usize = 8;
struct Workers(Vec<JoinHandle<()>>);
impl Workers {
    fn full(&mut self) -> bool {
        let mut index = 0;
        while index < self.0.len() {
            if self.0[index].is_finished() {
                let _ = self.0.swap_remove(index).join();
            } else {
                index += 1;
            }
        }
        self.0.len() >= CONTROL_WORKERS
    }
    fn spawn(&mut self, work: impl FnOnce() + Send + 'static) {
        assert!(self.0.len() < CONTROL_WORKERS);
        self.0.push(std::thread::spawn(work));
    }
}
impl Drop for Workers {
    fn drop(&mut self) {
        for worker in self.0.drain(..) {
            let _ = worker.join();
        }
    }
}

pub struct Instance {
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}
impl Instance {
    // The caller must already hold the exclusive SQLite writer lock. Only then
    // can a stale socket be removed without racing a live application instance.
    pub fn start(
        transport: &dyn crate::system::ControlTransport,
        path: crate::system::ControlEndpoint,
        app: tauri::AppHandle,
    ) -> Result<Self, String> {
        let listener = transport.listen(&path)?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut workers = Workers(Vec::new());
            while !thread_stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok(mut stream) => {
                        let _ = stream.write_timeout(Duration::from_secs(2));
                        if stream.verify_owner().is_err() {
                            continue;
                        }
                        if workers.full() {
                            let response = Response::failure(RpcError::new(
                                "busy",
                                "Control request limit reached; retry after pending work finishes",
                            ));
                            let _ = stream.write_all(&encode_response(&response));
                            let _ = stream.finish_write();
                            continue;
                        }
                        let app = app.clone();
                        let worker_stop = thread_stop.clone();
                        workers.spawn(move || {
                            let mut effect = Effect::None;
                            let result = (|| {
                                let bytes = client::read_message(
                                    stream.as_mut(),
                                    REQUEST_LIMIT,
                                    Duration::from_secs(2),
                                )?;
                                let request: Request =
                                    serde_json::from_slice(&bytes).map_err(|_| {
                                        RpcError::new(
                                            "invalid_request",
                                            "Malformed or unsupported request",
                                        )
                                    })?;
                                if request.version != VERSION {
                                    return Err(RpcError::new(
                                        "protocol_error",
                                        "Unsupported socket protocol version",
                                    ));
                                }
                                if worker_stop.load(Ordering::Acquire) {
                                    return Err(RpcError::new(
                                        "unavailable",
                                        "Application is shutting down",
                                    ));
                                }
                                control_dispatch::handle(&app, request.command)
                            })();
                            let response = match result {
                                Ok((data, next)) => {
                                    effect = next;
                                    Response::success(data)
                                }
                                Err(error) => Response::failure(error),
                            };
                            let bytes = encode_response(&response);
                            let _ = stream.write_all(&bytes);
                            let _ = stream.finish_write();
                            match effect {
                                Effect::None => {}
                                Effect::Show => {
                                    let handle = app.clone();
                                    let _ = app.run_on_main_thread(move || {
                                        if let Some(window) = handle.get_webview_window("main") {
                                            if crate::window_state::activate(&window).is_ok() {
                                                handle
                                                    .state::<crate::Lifecycle>()
                                                    .visible
                                                    .store(true, Ordering::Release);
                                            }
                                        }
                                    });
                                }
                                Effect::Quit => {
                                    let handle = app.clone();
                                    let _ = app.run_on_main_thread(move || handle.exit(0));
                                }
                            }
                        });
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        workers.full();
                        std::thread::sleep(Duration::from_millis(25))
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            stop,
            thread: Mutex::new(Some(thread)),
        })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.lock().unwrap().take() {
            if thread.thread().id() != std::thread::current().id() {
                let _ = thread.join();
            }
        }
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn control_workers_are_bounded_reaped_and_joined_on_shutdown() {
        let mut workers = Workers(Vec::new());
        let (ready, receive) = mpsc::channel();
        let mut releases = Vec::new();
        for _ in 0..CONTROL_WORKERS {
            assert!(!workers.full());
            let (release, wait) = mpsc::channel();
            releases.push(release);
            let ready = ready.clone();
            workers.spawn(move || {
                ready.send(()).unwrap();
                let _ = wait.recv();
            });
        }
        for _ in 0..CONTROL_WORKERS {
            receive.recv_timeout(Duration::from_secs(1)).unwrap();
        }
        assert!(workers.full());
        releases.pop().unwrap().send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while workers.full() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        let (done, finished) = mpsc::channel();
        workers.spawn(move || {
            done.send(()).unwrap();
        });
        finished.recv_timeout(Duration::from_secs(1)).unwrap();
        let (joined, receive_joined) = mpsc::channel();
        let joiner = std::thread::spawn(move || {
            drop(workers);
            joined.send(()).unwrap();
        });
        assert!(receive_joined.try_recv().is_err());
        drop(releases);
        receive_joined.recv_timeout(Duration::from_secs(1)).unwrap();
        joiner.join().unwrap();
    }
}
