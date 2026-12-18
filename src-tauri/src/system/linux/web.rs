//! Ephemeral Linux SSH endpoint. Only an authenticated upgrade may attach.
use crate::wire::{self, Frame};
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        DefaultBodyLimit, Request, State,
    },
    http::{HeaderMap, StatusCode, Uri},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use futures_util::{SinkExt, StreamExt};
use include_dir::{include_dir, Dir};
use std::future::IntoFuture;
use std::{
    ffi::OsString,
    fs::{self, File},
    io::Read,
    os::unix::fs::{FileTypeExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    signal::unix::{signal, SignalKind},
    time::timeout,
};
use tower_http::compression::CompressionLayer;

static DIST: Dir = include_dir!("$CARGO_MANIFEST_DIR/../dist");
const LIMIT: usize = 32 * 1024 * 1024;
const WAIT: Duration = Duration::from_secs(10);
const TTL: Duration = Duration::from_secs(120);
type Shared = Arc<Gateway>;
struct Gateway {
    host: String,
    endpoint: String,
    auth: Mutex<Auth>,
    connections: Arc<tokio::sync::Semaphore>,
}
struct Auth {
    link: Option<(String, Instant)>,
    grant: Option<String>,
    window: Instant,
    attempts: u32,
}
fn secret() -> std::io::Result<String> {
    let mut bytes = [0; 32];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
impl Auth {
    fn allow(&mut self) -> bool {
        if self.window.elapsed() >= WAIT {
            self.window = Instant::now();
            self.attempts = 0;
        }
        self.attempts = self.attempts.saturating_add(1);
        self.attempts <= 24
    }
    fn exchange(&mut self, value: &str) -> Option<String> {
        if !self.allow() {
            return None;
        }
        let (token, start) = self.link.as_ref()?;
        if start.elapsed() >= TTL || token != value {
            return None;
        }
        let grant = secret().ok()?;
        self.link = None;
        self.grant = Some(grant.clone());
        Some(grant)
    }
}
impl Gateway {
    fn issue(&self) -> std::io::Result<()> {
        let token = secret()?;
        self.auth.lock().unwrap().link = Some((token.clone(), Instant::now()));
        println!("Ongleet Web is ready.\n\nOpen in your browser:\nhttp://{}/#access={}\n\nPress Enter for another link or Ctrl+C to disconnect.",self.host,token);
        Ok(())
    }
}
struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
pub(crate) fn run(endpoint: &str, args: Vec<OsString>) -> Result<(), String> {
    let socket = if endpoint
        == crate::system::socket_path(
            &PathBuf::from(std::env::var_os("HOME").ok_or("Missing HOME")?)
                .join(".local/share/ongleet/.desktop-ipc"),
        )?
        .to_string_lossy()
    {
        Path::new(endpoint).with_file_name("ongleet-web.sock")
    } else {
        Path::new(endpoint).with_extension("web.sock")
    };
    if args == ["--print-web-socket"] {
        println!("{}", socket.display());
        return Ok(());
    }
    let port = match args.as_slice() {
        [flag] if flag == "--web-session" => 8765,
        [flag, p, value] if flag == "--web-session" && p == "--port" => value
            .to_string_lossy()
            .parse::<u16>()
            .ok()
            .filter(|v| *v > 0 && *v != 80)
            .ok_or("Invalid local port")?,
        _ => return Err("Unknown server arguments. Use --help".into()),
    };
    tokio::runtime::Runtime::new()
        .map_err(|e| e.to_string())?
        .block_on(serve(socket, endpoint, port))
        .map_err(|e| e.to_string())
}
async fn connect(endpoint: &str) -> std::io::Result<UnixStream> {
    let stream = UnixStream::connect(endpoint).await?;
    if stream.peer_cred()?.uid() != unsafe { libc::geteuid() } {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    Ok(stream)
}
async fn serve(socket: PathBuf, endpoint: &str, port: u16) -> std::io::Result<()> {
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(socket.with_extension("lock"))?;
    lock.try_lock()
        .map_err(|_| std::io::Error::other("Web session already running"))?;
    drop(connect(endpoint).await?);
    if fs::symlink_metadata(&socket).is_ok_and(|s| s.file_type().is_socket()) {
        fs::remove_file(&socket)?;
    }
    let listener = UnixListener::bind(&socket)?;
    let _cleanup = Cleanup(socket.clone());
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
    let state = Arc::new(Gateway {
        host: format!("127.0.0.1:{port}"),
        endpoint: endpoint.into(),
        auth: Mutex::new(Auth {
            link: None,
            grant: None,
            window: Instant::now(),
            attempts: 0,
        }),
        connections: Arc::new(tokio::sync::Semaphore::new(4)),
    });
    let app = Router::new()
        .route("/access", post(exchange))
        .route("/ws", get(upgrade))
        .fallback(get(asset))
        .layer(DefaultBodyLimit::max(64))
        .layer(CompressionLayer::new())
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state.clone());
    let mut hup = signal(SignalKind::hangup())?;
    let mut term = signal(SignalKind::terminate())?;
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    // A blocking Tokio stdin read would keep runtime shutdown waiting on SSH.
    std::thread::spawn(move || {
        for b in std::io::stdin().lock().bytes() {
            match b {
                Ok(b'\n') => {
                    if tx.blocking_send(()).is_err() {
                        break;
                    }
                }
                Ok(_) => (),
                Err(_) => break,
            }
        }
    });
    state.issue()?;
    let server = axum::serve(listener, app).into_future();
    tokio::pin!(server);
    loop {
        tokio::select! {
            result=&mut server=>return result,
            _=hup.recv()=>break,
            _=term.recv()=>break,
            _=tokio::signal::ctrl_c()=>break,
            next=rx.recv()=>if next.is_none(){break}else{state.issue()?}
        }
    }
    Ok(())
}
fn matches_header(h: &HeaderMap, key: &str, value: &str) -> bool {
    h.get_all(key).iter().count() == 1 && h.get(key).is_some_and(|v| v == value)
}
async fn guard(State(g): State<Shared>, req: Request, next: Next) -> Response {
    let h = req.headers();
    if !matches_header(h, "host", &g.host)
        || ((h.contains_key("origin") || matches!(req.uri().path(), "/access" | "/ws"))
            && !matches_header(h, "origin", &format!("http://{}", g.host)))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert("content-security-policy",format!("default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' blob: data:; connect-src 'self' ws://{}; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'",g.host).parse().unwrap());
    h.insert("x-content-type-options", "nosniff".parse().unwrap());
    h.entry("cache-control")
        .or_insert("no-store".parse().unwrap());
    res
}
async fn asset(uri: Uri) -> Response {
    let path = match uri.path() {
        "/" => "index.html",
        p if p.starts_with("/assets/") => &p[1..],
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let Some(file) = DIST.get_file(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let cache = if path == "index.html" {
        "no-store"
    } else {
        "private, max-age=31536000, immutable"
    };
    (
        [
            (
                "content-type",
                mime_guess::from_path(path)
                    .first_raw()
                    .unwrap_or("application/octet-stream"),
            ),
            ("cache-control", cache),
        ],
        file.contents(),
    )
        .into_response()
}
async fn exchange(State(g): State<Shared>, body: String) -> Result<String, StatusCode> {
    g.auth
        .lock()
        .unwrap()
        .exchange(&body)
        .ok_or(StatusCode::UNAUTHORIZED)
}
async fn upgrade(
    State(g): State<Shared>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response, StatusCode> {
    let permit = g
        .connections
        .clone()
        .try_acquire_owned()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    {
        let mut a = g.auth.lock().unwrap();
        if !a.allow()
            || !a.grant.as_ref().is_some_and(|key| {
                matches_header(
                    &headers,
                    "sec-websocket-protocol",
                    &format!("ongleet-v1, {key}"),
                )
            })
        {
            return Err(StatusCode::UNAUTHORIZED);
        }
    }

    Ok(ws
        .protocols(["ongleet-v1"])
        .max_message_size(LIMIT)
        .max_frame_size(LIMIT)
        .on_upgrade(move |socket| async move {
            let _slot = permit;
            let _ = bridge(socket, &g.endpoint).await;
        }))
}

type Failure = Box<dyn std::error::Error + Send + Sync>;
async fn record(reader: &mut (impl AsyncReadExt + Unpin)) -> Result<Vec<u8>, Failure> {
    let n = reader.read_u32().await? as usize;
    if !(1..=LIMIT).contains(&n) {
        return Err("Invalid IPC length".into());
    }
    let mut bytes = vec![0; n];
    reader.read_exact(&mut bytes).await?;
    Ok(bytes)
}
fn call(text: &str, last: &mut u64) -> Result<Vec<u8>, Failure> {
    let Frame::Call(id, name, args) = serde_json::from_str(text)? else {
        return Err("Expected call".into());
    };
    if id <= *last
        || !args.is_object()
        || !matches!(
            name.as_str(),
            "actions"
                | "project_config"
                | "project_actions"
                | "save_project_actions"
                | "default_actions"
                | "default_config"
                | "save_default_actions"
                | "parse_actions"
                | "format_actions"
                | "create_project"
                | "update_project"
                | "fold_project"
                | "close_project"
                | "create_tab"
                | "create_custom_tab"
                | "set_tab_layout"
                | "select_tab"
                | "rename_tab"
                | "configure_plugin_tab"
                | "configure_tab"
                | "reorder_tab"
                | "close_tab"
                | "open_tab"
                | "archives"
                | "archive_tab"
                | "restore_archive"
                | "purge_archive"
                | "prune_archives"
                | "sessions"
                | "create_session"
                | "update_session"
                | "select_session"
                | "reorder_session"
                | "reorder_project"
                | "close_session"
                | "application_status"
                | "picker_create_folder"
                | "picker_list"
                | "defaults"
                | "sdk_attach"
                | "sdk_detach"
                | "sdk_request"
                | "sdk_pty"
                | "sdk_pty_connect"
                | "sdk_tab_wake_pending"
                | "sdk_interaction"
                | "sdk_interaction_register"
                | "sdk_interaction_reply"
        )
        || (name == "sdk_request" && args["request"]["operation"] == "openFile")
    {
        return Err("Forbidden".into());
    }
    *last = id;
    Ok(wire::encode(&Frame::Call(id, name, args))?)
}
async fn bridge(mut ws: WebSocket, endpoint: &str) -> Result<(), Failure> {
    let deadline = Instant::now() + Duration::from_secs(2);
    let (ipc, response) = loop {
        let mut ipc = connect(endpoint).await?;
        ipc.write_all(&wire::encode(&Frame::Attach(wire::VERSION))?)
            .await?;
        let response = timeout(WAIT, record(&mut ipc)).await??;
        if matches!(serde_json::from_slice::<Frame>(&response)?, Frame::Retry)
            && Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(80)).await;
            continue;
        }
        break (ipc, response);
    };
    let accepted = matches!(
        serde_json::from_slice::<Frame>(&response)?,
        Frame::Accepted(wire::VERSION)
    );
    ws.send(Message::Text(String::from_utf8(response)?.into()))
        .await?;
    if !accepted {
        return Ok(());
    }
    let (mut reader, mut writer) = ipc.into_split();
    let (mut sink, mut source) = ws.split();
    let upstream = async {
        let mut last = 0;
        // Require JS consumption even if Firefox continues answering protocol pings.
        while let Some(message) = timeout(Duration::from_secs(60), source.next()).await? {
            match message? {
                Message::Text(s) if s == "alive" => (),
                Message::Text(s) => {
                    timeout(WAIT, writer.write_all(&call(&s, &mut last)?)).await??
                }
                Message::Ping(_) | Message::Pong(_) => (),
                _ => break,
            }
        }
        Ok::<(), Failure>(())
    };
    let downstream = async {
        loop {
            let bytes = record(&mut reader).await?;
            let msg = if bytes.starts_with(b"\0VT2") {
                Message::Binary(bytes.into())
            } else {
                Message::Text(String::from_utf8(bytes)?.into())
            };
            timeout(WAIT, sink.send(msg)).await??;
        }
    };
    tokio::select! {r=upstream=>r,r=downstream=>r}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn link_is_single_use_and_expires() {
        let mut auth = Auth {
            link: Some(("expired".into(), Instant::now() - TTL)),
            grant: None,
            window: Instant::now(),
            attempts: 0,
        };
        assert!(auth.exchange("expired").is_none());
        auth.link = Some(("valid".into(), Instant::now()));
        assert!(auth.exchange("").is_none());
        assert_eq!(auth.exchange("valid").unwrap().len(), 64);
        assert!(auth.exchange("valid").is_none());
        for _ in 0..24 {
            auth.allow();
        }
        assert!(!auth.allow());
    }
    #[test]
    fn reject_reordered_calls_and_private_frames() {
        let mut last = 0;
        for bad in [
            "{",
            r#"{"Attach":1}"#,
            r#"{"Call":[1,"shutdown",{}]}"#,
            r#"{"Call":[1,"asset",{}]}"#,
        ] {
            assert!(call(bad, &mut last).is_err());
        }
        let text = r#"{"Call":[2,"sessions",{}]}"#;
        assert!(call(text, &mut last).is_ok());
        assert!(call(text, &mut last).is_err());
    }
    #[tokio::test]
    async fn embedded_assets_only() {
        assert_eq!(asset("/".parse().unwrap()).await.status(), StatusCode::OK);
        assert_eq!(
            asset("/assets/../index.html".parse().unwrap())
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            asset("/src/main.tsx".parse().unwrap()).await.status(),
            StatusCode::NOT_FOUND
        );
    }
}
