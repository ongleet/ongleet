//! Desktop bridge. Only this process owns the WebView and its channels.
pub mod profiles;
use super::*;
use crate::core::desktop as desktop_input;
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tauri::{ipc::Channel, Emitter, Manager};
use tokio::sync::Semaphore;
use wire::{Frame, Stream, VERSION};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    server: String,
}

pub enum Target {
    Automatic,
    Local,
    Forwarded(system::ControlEndpoint),
}
impl Target {
    pub fn load(directory: &std::path::Path) -> Result<Self, String> {
        let path = directory.join("client.yaml");
        let value = match std::env::var("ONGLEET_SERVER") {
            Ok(value) => value,
            Err(std::env::VarError::NotPresent) => match std::fs::read_to_string(&path) {
                Ok(yaml) => {
                    serde_yaml_ng::from_str::<Config>(&yaml)
                        .map_err(|e| format!("Invalid {}: {e}", path.display()))?
                        .server
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::Automatic),
                Err(e) => return Err(format!("Cannot read {}: {e}", path.display())),
            },
            Err(e) => return Err(e.to_string()),
        };
        match value.as_str() {
            "auto" => Ok(Self::Automatic),
            "local" => Ok(Self::Local),
            _ => system::ControlEndpoint::forwarded(value.into()).map(Self::Forwarded),
        }
    }
}

pub fn connect(
    system: &system::SystemServices,
    directory: &std::path::Path,
    target: &Target,
    show_only: bool,
) -> Result<Option<Stream>, String> {
    let endpoint = match target {
        Target::Forwarded(endpoint) => endpoint.clone(),
        _ => wire::endpoint(system, directory)?,
    };
    let managed = matches!(target, Target::Automatic);
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut child = None;
    loop {
        let mut stream = match system.transport.connect(&endpoint) {
            Ok(stream) => stream,
            Err(error) if !managed => {
                return Err(format!("Configured Ongleet server unavailable: {error}"))
            }
            Err(_) => {
                if child.is_none() {
                    child = Some(
                        system
                            .processes
                            .spawn(
                                system::ProcessLaunch {
                                    executable: system.paths.application_executable()?,
                                    args: vec!["--server".into()],
                                    ..Default::default()
                                },
                                system::ProcessMode::TerminalApplication,
                            )?
                            .child,
                    );
                }
                if Instant::now() >= deadline {
                    return Err("Ongleet server failed to start".into());
                }
                thread::sleep(Duration::from_millis(40));

                continue;
            }
        };
        stream.verify_owner()?;
        stream
            .read_timeout(Duration::from_secs(5))
            .map_err(|e| e.to_string())?;
        stream
            .write_timeout(Duration::from_secs(5))
            .map_err(|e| e.to_string())?;
        let hello = if show_only {
            Frame::Activate(VERSION)
        } else if managed {
            Frame::Hello(VERSION, std::process::id())
        } else {
            Frame::Attach(VERSION)
        };
        wire::send(&mut stream, &hello)?;
        let reply = wire::read(&mut stream)
            .map_err(|error| format!("Ongleet server handshake failed: {error}"))?;
        return match reply {
            Frame::Accepted(VERSION) => {
                stream.allow_idle().map_err(|e| e.to_string())?;
                Ok(Some(stream))
            }
            Frame::Retry if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(50));
                continue;
            }
            Frame::Busy => Ok(None),
            _ => Err("Incompatible Ongleet server".into()),
        };
    }
}

type Reply = Result<Value, Value>;
#[derive(Default)]
struct Routes {
    pending: HashMap<u64, mpsc::Sender<Reply>>,
    outputs: HashMap<u64, (u64, String, Channel<Value>)>,
    failed: bool,
    generation: u64,
}
// Leave room for synchronous asset/reload calls and for replies that can
// unblock work already in flight. Wait before allocating a blocking worker.
struct Admission {
    input: Semaphore,
    input_capacity: Semaphore,
    ordinary: Semaphore,
    control: Semaphore,
    ordinary_capacity: Semaphore,
    control_capacity: Semaphore,
}
impl Default for Admission {
    fn default() -> Self {
        Self {
            input: Semaphore::new(8),
            input_capacity: Semaphore::new(128),
            ordinary: Semaphore::new(wire::MAX_IN_FLIGHT - 24),
            control: Semaphore::new(8),
            ordinary_capacity: Semaphore::new(1024),
            control_capacity: Semaphore::new(256),
        }
    }
}
impl Admission {
    fn lane(&self, name: &str, args: &Value) -> (&Semaphore, &Semaphore) {
        // A blocked PTY writer must never consume the last ACK slots.
        if name == "sdk_pty" && args["request"]["operation"] == "input" {
            return (&self.input, &self.input_capacity);
        }
        let control = match name {
            "sdk_interaction_reply" | "sdk_interaction_register" | "quit" => true,
            "sdk_pty" => args["request"]["operation"] == "acknowledge",
            "sdk_request" => matches!(
                args["request"]["operation"].as_str(),
                Some("cancel" | "httpCancel")
            ),
            _ => false,
        };
        if control {
            (&self.control, &self.control_capacity)
        } else {
            (&self.ordinary, &self.ordinary_capacity)
        }
    }
}
#[derive(Clone)]
pub struct Client {
    routes: Arc<Mutex<Routes>>,
    admission: Arc<Admission>,
    writer: Arc<Mutex<(u64, Stream)>>,
}
impl Client {
    pub fn start(mut stream: Stream, app: tauri::AppHandle) -> Result<Self, String> {
        let routes = Arc::new(Mutex::new(Routes::default()));
        let client = Self {
            routes: routes.clone(),
            admission: Arc::default(),
            writer: Arc::new(Mutex::new((0, stream.writer().map_err(|e| e.to_string())?))),
        };
        thread::spawn(move || {
            while let Ok(frame) = wire::read(&mut stream) {
                let frame = match frame {
                    Frame::TerminalData(route, seq, bytes) => Frame::Output(
                        route,
                        serde_json::json!(terminal_session::Output::Data { seq, bytes }),
                    ),
                    other => other,
                };
                match frame {
                    Frame::Reply(id, response) => {
                        if let Some(tx) = routes.lock().unwrap().pending.remove(&id) {
                            let _ = tx.send(response);
                        }
                    }
                    Frame::Output(seq, data) => {
                        let output = routes
                            .lock()
                            .unwrap()
                            .outputs
                            .get(&seq)
                            .map(|(_, _, o)| o.clone());
                        if let Some(output) = output {
                            let _ = output.send(data);
                        }
                    }
                    Frame::Event(name, value) => {
                        let _ = app.emit(&name, value);
                    }
                    Frame::Show => {
                        let handle = app.clone();
                        let _ = app.run_on_main_thread(move || {
                            if let Some(window) = handle.get_webview_window("main") {
                                let _ = window_state::activate(&window);
                            }
                        });
                    }
                    Frame::Exit => {
                        *routes.lock().unwrap() = Routes {
                            failed: true,
                            ..Default::default()
                        };
                        exit(&app, 0);
                        return;
                    }
                    _ => break,
                }
            }
            *routes.lock().unwrap() = Routes {
                failed: true,
                ..Default::default()
            };
            use tauri_plugin_dialog::DialogExt;
            app.dialog()
                .message("Ongleet server disconnected. Reopen Ongleet to recover saved sessions.")
                .show(move |_| exit(&app, 1));
        });
        Ok(client)
    }
    fn call(
        &self,
        name: String,
        args: Value,
        output: Option<Channel<Value>>,
        generation: Option<u64>,
    ) -> Reply {
        let (tx, rx) = mpsc::channel();
        let mut writer = self.writer.lock().unwrap();
        writer.0 += 1;
        let seq = writer.0;
        {
            let mut routes = self.routes.lock().unwrap();
            if routes.failed {
                return Err("Ongleet server disconnected".into());
            }
            if generation.is_some_and(|page| page != routes.generation) {
                return Err("WebView reloaded".into());
            }
            if routes.pending.len() >= wire::MAX_IN_FLIGHT {
                return Err("Too many pending desktop requests".into());
            }
            if name == "sdk_detach" || name == "sdk_pty_connect" {
                routes.outputs.retain(|_, (id, attachment, _)| {
                    args["id"] != *id || (name == "sdk_detach" && args["attachment"] != *attachment)
                });
            }
            if let Some(output) = output {
                routes.outputs.insert(
                    seq,
                    (
                        args["id"].as_u64().ok_or("Missing terminal id")?,
                        args["attachment"]
                            .as_str()
                            .ok_or("Missing attachment")?
                            .into(),
                        output,
                    ),
                );
            }
            routes.pending.insert(seq, tx);
        }
        if let Err(e) = wire::send(&mut writer.1, &Frame::Call(seq, name, args)) {
            let mut routes = self.routes.lock().unwrap();
            routes.pending.remove(&seq);
            routes.outputs.remove(&seq);
            return Err(e.into());
        }
        drop(writer);
        rx.recv()
            .unwrap_or_else(|_| Err("Server disconnected".into()))
    }
    pub fn asset(&self, path: &str) -> Result<(Vec<u8>, String), String> {
        let value = self
            .call("asset".into(), serde_json::json!({"path":path}), None, None)
            .map_err(|e| e.to_string())?;
        serde_json::from_value(value).map_err(|e| e.to_string())
    }
    pub fn reload(&self) {
        {
            let mut routes = self.routes.lock().unwrap();
            routes.generation += 1;
            routes.outputs.clear();
        }
        let _ = self.call("reload".into(), Value::Null, None, None);
    }
}
fn exit(app: &tauri::AppHandle, code: i32) {
    app.state::<Lifecycle>()
        .quitting
        .store(true, Ordering::Release);
    app.exit(code);
}

pub fn backend(invoke: tauri::ipc::Invoke) -> bool {
    let webview = invoke.message.webview();
    let name = invoke.message.command().to_owned();
    let tauri::ipc::InvokeBody::Json(args) = invoke.message.payload() else {
        return false;
    };
    let mut args = args.clone();
    let output = if name == "sdk_pty_connect" {
        // Older servers ignore this field and send JSON output.
        args["terminalProtocol"] = wire::TERMINAL_VERSION.into();
        let Ok(id) =
            serde_json::from_value::<tauri::ipc::JavaScriptChannelId>(args["output"].take())
        else {
            return false;
        };
        Some(id.channel_on(webview.clone()))
    } else {
        None
    };
    let app = webview.app_handle().clone();
    if name == "sdk_pty_connect" && matches!(app.state::<Target>().inner(), Target::Forwarded(_)) {
        args["windowed"] = Value::Bool(true);
    }
    let client = app.state::<Client>().inner().clone();
    let generation = client.routes.lock().unwrap().generation;
    tauri::async_runtime::spawn(async move {
        invoke.resolver.respond(
            forward(app, client, name, args, output, generation)
                .await
                .map_err(Into::into),
        );
    });
    true
}
async fn forward(
    app: tauri::AppHandle,
    client: Client,
    name: String,
    args: Value,
    output: Option<Channel<Value>>,
    generation: u64,
) -> Reply {
    let (lane, capacity) = client.admission.lane(&name, &args);
    let _queued = capacity
        .try_acquire()
        .map_err(|_| "Desktop request queue full")?;
    let slot = lane.acquire().await.map_err(|_| "Desktop disconnected")?;
    let open = name == "sdk_request" && args["request"]["operation"] == "openFile";
    let bridge = client.clone();
    let value = tauri::async_runtime::spawn_blocking(move || {
        bridge.call(name, args, output, Some(generation))
    })
    .await
    .map_err(|e| e.to_string())??;
    drop(slot);
    if open {
        let path = value.as_str().ok_or("Invalid file path")?;
        let uri = app
            .state::<system::SystemServices>()
            .desktop
            .file_uri(std::path::Path::new(path));
        desktop_input::open_terminal_link(app, uri).await?;
        return Ok(Value::Null);
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn saturated_requests_leave_room_for_acks_and_interaction_replies() {
        let admission = Admission::default();
        let (ordinary, _) = admission.lane("sessions", &Value::Null);
        let occupied = ordinary
            .acquire_many(ordinary.available_permits() as u32)
            .await
            .unwrap();
        assert!(ordinary.try_acquire().is_err());
        let input = serde_json::json!({"request":{"operation":"input"}});
        let _inputs = admission
            .lane("sdk_pty", &input)
            .0
            .try_acquire_many(8)
            .unwrap();
        let ack = serde_json::json!({"request":{"operation":"acknowledge"}});
        let _ack = admission.lane("sdk_pty", &ack).0.try_acquire().unwrap();
        let _reply = admission
            .lane("sdk_interaction_reply", &Value::Null)
            .0
            .try_acquire()
            .unwrap();
        drop(occupied);
        assert!(ordinary.try_acquire().is_ok());
    }
}
