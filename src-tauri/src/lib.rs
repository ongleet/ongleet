mod actions;
mod application;
mod branding;
mod codex;
mod control;
#[path = "control/dispatch.rs"]
mod control_dispatch;
#[path = "control/wait.rs"]
mod control_wait;
mod core;
mod diagnostics;
mod runtime;
pub mod system;
use crate::core::desktop as desktop_input;
mod client;
mod instance;
mod operations;
mod plugins;
mod server;
mod session;
mod storage;
mod terminal_session;
mod window_state;
mod wire;
mod workspace;
use session::{SessionRegistry, Snapshot, TabConfig};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use tauri::{Emitter, Manager, State};
use terminal_session::Status;

#[tauri::command]
fn platform_capabilities(
    services: State<'_, system::SystemServices>,
) -> system::PlatformCapabilities {
    services.desktop.capabilities()
}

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

pub fn launch(services: system::SystemServices) {
    if codex::run_if_requested(&services) {
        return;
    }
    if system::run_helper_if_requested() {
        return;
    }
    if let Err(error) = run(services) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn run(services: system::SystemServices) -> Result<(), String> {
    let directory = services
        .paths
        .data_directory(control::paths::APPLICATION_ID)?;
    let socket = services.paths.control_endpoint(&directory)?;
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--server"] {
        return server::run(services, directory, socket);
    }
    if args == ["--help"] {
        println!("Ongleet\n  (no arguments)  Start or show the application\n  --show          Show a running instance; fail if unavailable\n  --foreground    Keep the GUI attached to the launching terminal\n  --migrate       Migrate config/data and database schema without opening a window");
        return Ok(());
    }
    if args == ["--migrate"] {
        branding::migrate_with(
            services.files.as_ref(),
            &directory,
            &services.paths.config_directory()?,
        )?;
        if let Err(error) = tauri::async_runtime::block_on(core::credentials::migrate_with(
            services.secrets.as_ref(),
        )) {
            if error.starts_with("Conflicting") {
                return Err(error);
            }
            eprintln!("{error}");
        }
        let _store = storage::MetadataStore::open_with(&directory, services.files.as_ref())?;
        branding::migrate_yaml(services.files.as_ref(), &services.paths.config_directory()?)?;
        actions::migrate_projects(&services.paths.config_directory()?)?;
        println!(
            "Ongleet config: {}\nOngleet database: {}",
            services.paths.config_directory()?.display(),
            directory.join("workspaces.sqlite3").display()
        );
        return Ok(());
    }
    if !args.is_empty() && args != ["--show"] && args != ["--foreground"] {
        return Err("Unknown arguments; use --help".into());
    }
    if instance::show(services.transport.as_ref(), &socket).is_ok() {
        return Ok(());
    }
    if args == ["--show"] {
        return Err("Application unavailable; --show never starts it".into());
    }
    if args != ["--foreground"]
        && !tauri::is_dev()
        && instance::detach_terminal_launch(&services, &socket)?
    {
        return Ok(());
    }
    let Some(connection) = client::connect(&services, &directory)? else {
        return Ok(());
    };
    let context = tauri::generate_context!();
    if let Err(error) =
        diagnostics::init(services.files.clone(), services.paths.as_ref(), &directory)
    {
        eprintln!("{error}");
    }
    // GTK's fallback Wayland app ID must match the installed desktop filename.
    // Keep the GTK application non-unique so isolated XDG instances still work.
    services.desktop.initialize();
    services
        .desktop
        .configure_builder(tauri::Builder::default())
        .register_uri_scheme_protocol("ongleet-plugin", |context, request| {
            let result = context
                .app_handle()
                .state::<client::Client>()
                .asset(request.uri().path());
            match result {
                Ok((bytes, mime)) => tauri::http::Response::builder()
                    .header("Content-Type", mime)
                    .header("Access-Control-Allow-Origin", "*")
                    .header("Cache-Control", "no-store")
                    .body(bytes)
                    .unwrap(),
                Err(_) => tauri::http::Response::builder()
                    .status(404)
                    .body(Vec::new())
                    .unwrap(),
            }
        })
        .manage(services.clone())
        .manage(Lifecycle::default())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            services.desktop.install_menu(app)?;
            window_state::WindowState::install(app, directory.clone())?;
            diagnostics::install(app.handle())?;
            #[cfg(feature = "profiling")]
            if diagnostics::enabled() {
                if let Some(window) = app.get_webview_window("main") {
                    window.open_devtools();
                }
            }
            app.manage(client::Client::start(connection, app.handle().clone())?);
            Ok(())
        })
        .on_page_load(|webview, payload| {
            webview
                .state::<system::SystemServices>()
                .desktop
                .page_load(format!("{:?}", payload.event()));
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                if let Some(state) = webview.try_state::<client::Client>() {
                    state.reload();
                }
            }
        })
        .on_window_event(|window, event| {
            diagnostics::record(format_args!("window event={event:?}"));
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                window.state::<window_state::WindowState>().save();
                api.prevent_close();
                let _ = window.emit("application-close-requested", ());
            }
        })
        .invoke_handler(move |invoke| {
            if !matches!(
                invoke.message.command(),
                "platform_capabilities"
                    | "diagnostics_enabled"
                    | "set_diagnostics"
                    | "terminal_clipboard"
                    | "write_primary_selection"
                    | "open_terminal_link"
            ) {
                return client::backend(invoke);
            }
            desktop_handler()(invoke)
        })
        .build(context)
        .map_err(|e| e.to_string())?
        .run(|app, event| {
            if app
                .state::<system::SystemServices>()
                .desktop
                .reopen_requested(&event)
            {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window_state::activate(&window);
                }
            }
            if !matches!(event, tauri::RunEvent::MainEventsCleared) {
                diagnostics::record(format_args!("application event={event:?}"));
            }
            if let tauri::RunEvent::ExitRequested { api, .. } = &event {
                if !app.state::<Lifecycle>().quitting.load(Ordering::Acquire) {
                    api.prevent_exit();
                }
            }
            if let tauri::RunEvent::Exit = event {
                app.state::<window_state::WindowState>().save();
            }
        });
    Ok(())
}

fn desktop_handler() -> impl Fn(tauri::ipc::Invoke) -> bool {
    tauri::generate_handler![
        platform_capabilities,
        diagnostics::diagnostics_enabled,
        diagnostics::set_diagnostics,
        desktop_input::terminal_clipboard,
        desktop_input::write_primary_selection,
        desktop_input::open_terminal_link
    ]
}
