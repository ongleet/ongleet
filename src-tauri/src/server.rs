//! Single writer and owner of all live workspace resources.
use super::*;
use std::{
    io::Write,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
use wire::{Frame, Stream, VERSION};

const GRACE: Duration = Duration::from_secs(120);
pub type Host = Arc<Server>;
#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Managed,
    Standalone,
}
pub struct Server {
    pub mode: Mode,
    pub registry: AppRegistry,
    pub lifecycle: Lifecycle,
    pub services: system::SystemServices,
    active: Mutex<Option<Arc<Peer>>>,
    stopped: AtomicBool,
}

pub struct Peer {
    pub pid: u32,
    writer: Mutex<Stream>,
    dead: AtomicBool,
}
impl Peer {
    pub fn send(&self, frame: Frame) -> Result<(), String> {
        let bytes = wire::encode(&frame)?;
        let mut stream = self.writer.lock().unwrap();
        if self.dead.load(Ordering::Acquire) {
            return Err("Desktop unavailable".into());
        }
        stream.write_all(&bytes).map_err(|e| {
            self.dead.store(true, Ordering::Release);
            e.to_string()
        })
    }
}
impl Server {
    pub fn peer(&self) -> Result<Arc<Peer>, String> {
        self.active
            .lock()
            .unwrap()
            .clone()
            .ok_or("Desktop unavailable".into())
    }
    pub fn connected(&self) -> bool {
        self.peer().is_ok_and(|p| !p.dead.load(Ordering::Acquire))
    }
    pub fn push(&self, frame: Frame) -> Result<(), String> {
        self.peer()?.send(frame)
    }
    pub fn emit(&self, name: &str, value: impl serde::Serialize) -> Result<(), String> {
        self.push(Frame::Event(name.into(), serde_json::json!(value)))
    }
    pub fn stop(&self) {
        let _ = self.push(Frame::Exit);
        self.stopped.store(true, Ordering::Release);
    }
    pub fn disconnect_view(&self) {
        let mut registry = self.registry.0.lock().unwrap();
        registry.runtime.interactions.disconnect();
        let tabs: Vec<_> = registry
            .runtime
            .sdk_attachments
            .drain()
            .map(|(tab, _)| tab)
            .collect();
        let _ = registry.runtime.cancel_plugin_jobs(&tabs);
        registry.runtime.file_watches.clear();
        for id in tabs {
            registry.runtime.focus_notification(id, false);
        }
        for terminal in registry.runtime.terminals.values() {
            terminal.disconnect();
        }
    }
}

fn requests(app: Host, peer: Arc<Peer>, mut stream: Stream, rt: tokio::runtime::Handle) {
    let mut workers = Vec::<tokio::task::JoinHandle<()>>::new();
    let mut last = 0;
    while let Ok(Frame::Call(id, name, args)) = wire::read(&mut stream) {
        if id <= last || peer.dead.load(Ordering::Acquire) {
            break;
        }
        last = id;
        workers.retain(|w| !w.is_finished());
        if workers.len() >= wire::MAX_IN_FLIGHT {
            let _ = peer.send(Frame::Reply(id, Err("Server busy".into())));
            continue;
        }
        let (host, target, runtime) = (app.clone(), peer.clone(), rt.clone());
        workers.push(rt.spawn_blocking(move || {
            if target.dead.load(Ordering::Acquire) {
                return;
            }
            let response = runtime.block_on(operations::dispatch(host.clone(), id, &name, args));
            let quit = name == "quit" && response.is_ok();
            if target.send(Frame::Reply(id, response)).is_err() {
                let _ = target.send(Frame::Reply(
                    id,
                    Err("Response exceeds desktop limit".into()),
                ));
            }
            if quit {
                if host.mode == Mode::Standalone {
                    let _ = target.send(Frame::Exit);
                } else {
                    host.stop();
                }
            }
        }));
    }
    peer.dead.store(true, Ordering::Release);
    app.disconnect_view();
    for worker in workers {
        let _ = rt.block_on(worker);
    }
    app.disconnect_view();
}

pub fn run(
    services: system::SystemServices,
    directory: PathBuf,
    socket: system::ControlEndpoint,
    mode: Mode,
) -> Result<(), String> {
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    branding::migrate_with(
        services.files.as_ref(),
        &directory,
        &services.paths.config_directory()?,
    )?;
    if let Err(error) = runtime.block_on(core::credentials::migrate_with(services.secrets.as_ref()))
    {
        if error.starts_with("Conflicting") {
            return Err(error);
        }
        eprintln!("{error}");
    }
    let mut registry = SessionRegistry::open_with(&directory, services.clone())?;
    branding::migrate_yaml(services.files.as_ref(), &services.paths.config_directory()?)?;
    actions::migrate_projects(&services.paths.config_directory()?)?;
    registry.set_actions_directory(services.paths.config_directory()?);
    let listener = services
        .transport
        .listen(&wire::endpoint(&services, &directory)?)?;
    let host = Arc::new(Server {
        mode,
        services: services.clone(),
        registry: AppRegistry(Arc::new(Mutex::new(registry))),
        lifecycle: Lifecycle::default(),
        active: Mutex::new(None),
        stopped: AtomicBool::new(false),
    });
    let control =
        instance::Instance::start(services.transport.as_ref(), socket.clone(), host.clone())?;
    #[cfg(feature = "server")]
    if mode == Mode::Standalone {
        diagnostics::init(services.files.clone(), services.paths.as_ref(), &directory)
            .unwrap_or_else(|e| eprintln!("Server diagnostics unavailable: {e}"));
        eprintln!(
            "Ongleet server listening on {}",
            wire::endpoint(&services, &directory)?.address()?
        );
        let app = host.clone();
        runtime.spawn(async move {
            #[cfg(unix)]
            {
                use tokio::signal::unix::{signal, SignalKind};
                let Ok(mut term) = signal(SignalKind::terminate()) else {
                    return;
                };
                tokio::select! { _=term.recv()=>{}, _=tokio::signal::ctrl_c()=>{} }
            }
            #[cfg(not(unix))]
            if tokio::signal::ctrl_c().await.is_err() {
                return;
            }
            app.lifecycle.quitting.store(true, Ordering::Release);
        });
    }
    let mut deadline = Some(Instant::now() + Duration::from_secs(20));
    let mut reader = None::<thread::JoinHandle<()>>;
    while !host.stopped.load(Ordering::Acquire) {
        #[cfg(feature = "server")]
        if mode == Mode::Standalone && host.lifecycle.quitting.load(Ordering::Acquire) {
            break;
        }
        if reader.as_ref().is_some_and(|r| r.is_finished()) {
            let _ = reader.take().unwrap().join();
            host.active.lock().unwrap().take();
            deadline.get_or_insert_with(|| Instant::now() + GRACE);
        }
        if deadline.is_none() && !host.connected() {
            deadline = Some(Instant::now() + GRACE);
        }
        if mode == Mode::Managed && deadline.is_some_and(|d| Instant::now() >= d) {
            break;
        }
        let mut stream = match listener.accept() {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        if stream.verify_owner().is_err()
            || stream.read_timeout(Duration::from_secs(2)).is_err()
            || stream.write_timeout(Duration::from_secs(5)).is_err()
        {
            continue;
        }
        let pid = match wire::read(&mut stream) {
            Ok(Frame::Hello(VERSION, pid)) => pid,
            Ok(Frame::Attach(VERSION)) if mode == Mode::Standalone => std::process::id(),
            Ok(Frame::Activate(VERSION)) if mode == Mode::Standalone => {
                if host.push(Frame::Show).is_ok() {
                    let _ = wire::send(&mut stream, &Frame::Busy);
                }
                continue;
            }
            _ => continue,
        };
        if reader.is_some() && !host.connected() {
            let _ = wire::send(&mut stream, &Frame::Retry);
            continue;
        }
        if reader.is_some() {
            let _ = wire::send(&mut stream, &Frame::Busy);
            let _ = host.push(Frame::Show);
            continue;
        }
        if wire::send(&mut stream, &Frame::Accepted(VERSION)).is_err() {
            continue;
        }
        stream.allow_idle().map_err(|e| e.to_string())?;
        let writer = stream.writer().map_err(|e| e.to_string())?;
        let peer = Arc::new(Peer {
            pid: if mode == Mode::Standalone {
                std::process::id()
            } else {
                pid
            },
            writer: Mutex::new(writer),
            dead: AtomicBool::new(false),
        });
        *host.active.lock().unwrap() = Some(peer.clone());
        deadline = None;
        let (app, rt) = (host.clone(), runtime.handle().clone());
        reader = Some(thread::spawn(move || requests(app, peer, stream, rt)));
    }
    host.registry.0.lock().unwrap().runtime.release_waits();
    control.stop();
    if !host.stopped.load(Ordering::Acquire) {
        if !host.registry.0.lock().unwrap().runtime.shutdown_complete {
            application::lifecycle::shutdown(&host.registry.0, true)?;
        }
        let _ = host.push(Frame::Exit);
    }
    runtime.shutdown_background();
    Ok(())
}
