mod actions;
mod application;
mod branding;
#[cfg(feature = "desktop")]
mod client;
mod codex;
mod control;
#[path = "control/dispatch.rs"]
mod control_dispatch;
#[path = "control/wait.rs"]
mod control_wait;
mod core;
#[cfg(feature = "desktop")]
mod desktop;
mod diagnostics;
mod instance;
mod operations;
mod plugins;
mod runtime;
mod server;
mod session;
mod storage;
pub mod system;
mod terminal_session;
#[cfg(feature = "desktop")]
mod window_state;
mod wire;
mod workspace;
use session::{SessionRegistry, Snapshot, TabConfig};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use terminal_session::Status;

#[derive(Clone)]
struct AppRegistry(Arc<Mutex<SessionRegistry>>);

struct Lifecycle {
    quitting: AtomicBool,
    visible: AtomicBool,
}
impl Default for Lifecycle {
    fn default() -> Self {
        Self {
            quitting: AtomicBool::new(false),
            visible: AtomicBool::new(true),
        }
    }
}

#[cfg(feature = "desktop")]
pub fn launch(services: system::SystemServices) {
    if codex::run_if_requested(&services) {
        return;
    }
    if system::run_helper_if_requested() {
        return;
    }
    if let Err(error) = desktop::run(services) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(feature = "server")]
pub fn serve(services: system::SystemServices) -> Result<(), String> {
    if codex::run_if_requested(&services) || system::run_helper_if_requested() {
        return Ok(());
    }
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args == ["--help"] {
        #[cfg(feature = "web")]
        println!("ongleet-server --print-web-socket | --web-session [--port PORT]");
        println!("ongleet-server [--print-socket]\nRun the workspace server in the foreground. Stop with ongleet app quit --confirm.");
        return Ok(());
    }
    let directory = services
        .paths
        .data_directory(control::paths::APPLICATION_ID)?;
    if args == ["--print-socket"] {
        println!("{}", wire::endpoint(&services, &directory)?.address()?);
        return Ok(());
    }
    #[cfg(feature = "web")]
    if !args.is_empty() {
        return system::web::run(
            &directory,
            wire::endpoint(&services, &directory)?.address()?,
            args,
        );
    }
    if !args.is_empty() {
        return Err("Unknown server arguments. Use --help".into());
    }
    let socket = services.paths.control_endpoint(&directory)?;
    server::run(services, directory, socket, server::Mode::Standalone)
}
