use super::*;
use crate::core::desktop as desktop_input;
use tauri::{Emitter, Manager, State};
#[tauri::command]
fn forwarded_server(target: State<'_, client::Target>) -> bool {
    matches!(target.inner(), client::Target::Forwarded(_))
}

#[tauri::command]
fn platform_capabilities(
    services: State<'_, system::SystemServices>,
) -> system::PlatformCapabilities {
    services.desktop.capabilities()
}

pub(super) fn run(services: system::SystemServices) -> Result<(), String> {
    let directory = services
        .paths
        .data_directory(control::paths::APPLICATION_ID)?;
    let socket = services.paths.control_endpoint(&directory)?;
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--server"] {
        return server::run(services, directory, socket, server::Mode::Managed);
    }
    if args == ["--help"] {
        println!("Ongleet\n  (no arguments)  Start or show the application\n  --show          Show a running instance; fail if unavailable\n  --foreground    Keep the GUI attached to the launching terminal\n  --profile NAME  Connect through a named SSH profile\n  --list-profiles List SSH profiles without connecting\n  --migrate       Migrate config/data and database schema without opening a window");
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
    let config = services.paths.config_directory()?;
    if args == ["--list-profiles"] {
        for name in client::profiles::list(&config)? {
            println!("{name}");
        }
        return Ok(());
    }
    let profile = if let Some(index) = args.iter().position(|v| v == "--profile") {
        if index + 1 == args.len() {
            return Err("--profile requires a name".into());
        }
        args.remove(index);
        Some(args.remove(index))
    } else {
        None
    };
    if !args.is_empty() && args != ["--show"] && args != ["--foreground"] {
        return Err("Unknown arguments; use --help".into());
    }
    let (target, mut tunnel) = if let Some(name) = profile {
        let (target, tunnel) = client::profiles::open(&services, &config, &name)?;
        (target, Some(tunnel))
    } else {
        (client::Target::load(&config)?, None)
    };
    let forwarded = matches!(target, client::Target::Forwarded(_));
    if matches!(target, client::Target::Automatic) {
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
    }
    let Some(connection) = client::connect(&services, &directory, &target, args == ["--show"])?
    else {
        return Ok(());
    };
    if forwarded {
        services
            .files
            .private_directory(&directory, true)
            .map_err(|e| e.to_string())?;
    }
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
        .manage(target)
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
                "forwarded_server"
                    | "platform_capabilities"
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
        .run(move |app, event| {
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
                drop(tunnel.take());
            }
        });
    Ok(())
}

fn desktop_handler() -> impl Fn(tauri::ipc::Invoke) -> bool {
    tauri::generate_handler![
        forwarded_server,
        platform_capabilities,
        diagnostics::diagnostics_enabled,
        diagnostics::set_diagnostics,
        desktop_input::terminal_clipboard,
        desktop_input::write_primary_selection,
        desktop_input::open_terminal_link
    ]
}
