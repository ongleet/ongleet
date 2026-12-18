use super::*;
use serde_json::{json, Value};
fn installed_plugins(state: &AppRegistry) -> Result<serde_json::Value, String> {
    Ok(serde_json::json!(state
        .0
        .lock()
        .map_err(|e| e.to_string())?
        .plugins
        .installed()))
}

fn actions(
    services: &system::SystemServices,
    state: &AppRegistry,
    session_id: u64,
) -> Result<Vec<actions::Action>, String> {
    let registry = state.0.lock().map_err(|e| e.to_string())?;
    let group = registry.session_project(session_id)?;
    actions::load_project_with_catalog(
        &registry.plugins,
        services,
        &services.paths.config_directory()?,
        group,
    )
}

fn project_config(
    services: &system::SystemServices,
    state: &AppRegistry,
    id: u64,
) -> Result<String, String> {
    state.0.lock().map_err(|e| e.to_string())?.project(id)?;
    let directory = services.paths.config_directory()?;
    actions::load_project_with_catalog(
        &state.0.lock().map_err(|e| e.to_string())?.plugins,
        services,
        &directory,
        id,
    )?;
    Ok(actions::project_path(&directory, id)
        .to_string_lossy()
        .into())
}

fn project_actions(
    services: &system::SystemServices,
    state: &AppRegistry,
    id: u64,
) -> Result<String, String> {
    state.0.lock().map_err(|e| e.to_string())?.project(id)?;
    actions::read_project_yaml_with(services, &services.paths.config_directory()?, id)
}

fn save_project_actions(
    services: &system::SystemServices,
    state: &AppRegistry,
    id: u64,
    yaml: String,
) -> Result<(), String> {
    let registry = state.0.lock().map_err(|e| e.to_string())?;
    registry.project(id)?;
    actions::save_project_yaml_with_catalog(
        &registry.plugins,
        services.files.as_ref(),
        &services.paths.config_directory()?,
        id,
        &yaml,
    )
}

fn default_actions(services: &system::SystemServices) -> Result<String, String> {
    actions::read_default_yaml_with(services, &services.paths.config_directory()?)
}

fn default_config(services: &system::SystemServices) -> Result<String, String> {
    Ok(services
        .paths
        .config_directory()?
        .join("actions.yaml")
        .to_string_lossy()
        .into())
}

fn save_default_actions(
    state: &AppRegistry,
    services: &system::SystemServices,
    yaml: String,
) -> Result<(), String> {
    actions::save_default_yaml_with_catalog(
        &state.0.lock().map_err(|e| e.to_string())?.plugins,
        services.files.as_ref(),
        &services.paths.config_directory()?,
        &yaml,
    )
}

fn parse_actions(state: &AppRegistry, yaml: String) -> Result<actions::Config, String> {
    actions::parse_config_with_catalog(&yaml, &state.0.lock().map_err(|e| e.to_string())?.plugins)
}

fn format_actions(state: &AppRegistry, config: actions::Config) -> Result<String, String> {
    let yaml = serde_yaml_ng::to_string(&config).map_err(|e| e.to_string())?;
    actions::parse_config_with_catalog(&yaml, &state.0.lock().map_err(|e| e.to_string())?.plugins)?;
    Ok(yaml)
}

fn create_project(
    state: &AppRegistry,
    name: String,
    root_directory: String,
) -> Result<Snapshot, String> {
    state
        .0
        .lock()
        .map_err(|e| e.to_string())?
        .create_project(name, root_directory)
}

fn update_project(
    state: &AppRegistry,
    id: u64,
    name: String,
    root_directory: String,
) -> Result<Snapshot, String> {
    state
        .0
        .lock()
        .map_err(|e| e.to_string())?
        .update_project(id, name, root_directory)
}

fn fold_project(state: &AppRegistry, id: u64, collapsed: bool) -> Result<Snapshot, String> {
    state
        .0
        .lock()
        .map_err(|e| e.to_string())?
        .fold_project(id, collapsed)
}

fn close_project(state: &AppRegistry, id: u64) -> Result<Snapshot, String> {
    state.0.lock().map_err(|e| e.to_string())?.close_project(id)
}

fn create_tab(
    services: &system::SystemServices,
    state: &AppRegistry,
    session_id: u64,
    action_id: String,
) -> Result<Snapshot, String> {
    let template = actions(services, state, session_id)?
        .into_iter()
        .find(|t| t.id == action_id)
        .ok_or("Action is unavailable")?;
    if template.kind == "command" {
        return Err("External actions cannot open a tab".into());
    }
    state
        .0
        .lock()
        .map_err(|e| e.to_string())?
        .create_plugin_tab_with_focus(
            session_id,
            template.name,
            template.kind,
            template.config_version,
            template.config,
            true,
        )
}

fn create_custom_tab(
    state: &AppRegistry,
    session_id: u64,
    name: String,
    kind: String,
    config_version: u32,
    config: serde_json::Value,
) -> Result<Snapshot, String> {
    state
        .0
        .lock()
        .map_err(|e| e.to_string())?
        .create_plugin_tab_with_focus(session_id, name, kind, config_version, config, true)
}

async fn run_external_action(
    services: &system::SystemServices,
    app: crate::server::Host,
    state: &AppRegistry,
    session_id: u64,
    action_id: String,
) -> Result<u32, String> {
    let directory = services.paths.config_directory()?;
    let services = services.clone();
    let registry = state.0.clone();
    tokio::task::spawn_blocking(move || {
        let prepared = registry
            .lock()
            .map_err(|e| e.to_string())?
            .prepare_external(session_id, &action_id, &directory)?;
        actions::external::launch_with(
            &services,
            prepared,
            Arc::new(move |exit| {
                let _ = app.emit("external-action-exited", exit);
            }),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

fn set_tab_layout(
    state: &AppRegistry,
    id: u64,
    direction: Option<String>,
    secondary: Vec<u64>,
    selected: Option<u64>,
    ratio: f64,
) -> Result<Snapshot, String> {
    state
        .0
        .lock()
        .map_err(|e| e.to_string())?
        .set_tab_layout(id, direction, secondary, selected, ratio)
}

fn select_tab(state: &AppRegistry, id: u64) -> Result<Snapshot, String> {
    state.0.lock().map_err(|e| e.to_string())?.select_tab(id)
}

fn rename_tab(state: &AppRegistry, id: u64, name: String) -> Result<Snapshot, String> {
    state
        .0
        .lock()
        .map_err(|e| e.to_string())?
        .rename_tab(id, name)
}

fn configure_plugin_tab(
    state: &AppRegistry,
    id: u64,
    config: serde_json::Value,
) -> Result<Snapshot, String> {
    state
        .0
        .lock()
        .map_err(|e| e.to_string())?
        .configure_plugin_tab(id, config)
}

fn configure_tab(state: &AppRegistry, id: u64, config: TabConfig) -> Result<Snapshot, String> {
    state
        .0
        .lock()
        .map_err(|e| e.to_string())?
        .configure_tab(id, config)
}

fn reorder_tab(state: &AppRegistry, id: u64, position: usize) -> Result<Snapshot, String> {
    state
        .0
        .lock()
        .map_err(|e| e.to_string())?
        .reorder_tab(id, position)
}

async fn close_tab(state: &AppRegistry, id: u64, confirmed: bool) -> Result<Snapshot, String> {
    let registry = state.0.clone();
    tokio::task::spawn_blocking(move || {
        application::lifecycle::close_tab(&registry, id, confirmed, false)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn open_tab(state: &AppRegistry, id: u64) -> Result<Snapshot, String> {
    state.0.lock().map_err(|e| e.to_string())?.open_tab(id)
}

fn archives(state: &AppRegistry) -> Result<session::archives::ArchiveList, String> {
    Ok(state.0.lock().map_err(|e| e.to_string())?.archives())
}
async fn archive_tab(state: &AppRegistry, id: u64, confirmed: bool) -> Result<Snapshot, String> {
    let registry = state.0.clone();
    tokio::task::spawn_blocking(move || {
        application::lifecycle::close_tab(&registry, id, confirmed, true)
    })
    .await
    .map_err(|e| e.to_string())?
}
async fn restore_archive(state: &AppRegistry, id: u64) -> Result<Snapshot, String> {
    let registry = state.0.clone();
    tokio::task::spawn_blocking(move || {
        registry
            .lock()
            .map_err(|e| e.to_string())?
            .restore_archive(id)
    })
    .await
    .map_err(|e| e.to_string())?
}
async fn purge_archive(state: &AppRegistry, id: u64, confirmed: bool) -> Result<Snapshot, String> {
    let registry = state.0.clone();
    tokio::task::spawn_blocking(move || {
        registry
            .lock()
            .map_err(|e| e.to_string())?
            .purge_archive(id, confirmed)
    })
    .await
    .map_err(|e| e.to_string())?
}
async fn prune_archives(state: &AppRegistry, confirmed: bool) -> Result<usize, String> {
    if !confirmed {
        return Err("Explicit confirmation is required to prune archives".into());
    }
    let registry = state.0.clone();
    tokio::task::spawn_blocking(move || {
        registry
            .lock()
            .map_err(|e| e.to_string())?
            .purge_expired_archives(session::archives::now()?)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn sessions(state: &AppRegistry) -> Result<Snapshot, String> {
    Ok(state.0.lock().map_err(|e| e.to_string())?.snapshot())
}

fn create_session(
    services: &system::SystemServices,
    state: &AppRegistry,
    name: String,
    directory: String,
    project_id: Option<u64>,
    description: Option<String>,
) -> Result<Snapshot, String> {
    let directory_config = services.paths.config_directory()?;
    let mut registry = state.0.lock().map_err(|e| e.to_string())?;
    registry.create_from_first_action(
        project_id,
        name,
        directory,
        &directory_config,
        description.unwrap_or_default(),
        true,
    )
}

fn update_session(
    state: &AppRegistry,
    id: u64,
    name: String,
    directory: String,
    project_id: Option<u64>,
    description: Option<String>,
) -> Result<Snapshot, String> {
    let mut registry = state.0.lock().map_err(|e| e.to_string())?;
    let project_id = project_id.unwrap_or(registry.session_project(id)?);
    registry.update_details(id, project_id, name, directory, description)
}

fn select_session(state: &AppRegistry, id: u64) -> Result<Snapshot, String> {
    state.0.lock().map_err(|e| e.to_string())?.select(id)
}

fn reorder_session(state: &AppRegistry, id: u64, position: usize) -> Result<Snapshot, String> {
    state
        .0
        .lock()
        .map_err(|e| e.to_string())?
        .reorder(id, position)
}

fn reorder_project(state: &AppRegistry, id: u64, position: usize) -> Result<Snapshot, String> {
    state
        .0
        .lock()
        .map_err(|e| e.to_string())?
        .reorder_project(id, position)
}

async fn close_session(state: &AppRegistry, id: u64, confirmed: bool) -> Result<Snapshot, String> {
    let registry = state.0.clone();
    tokio::task::spawn_blocking(move || {
        application::lifecycle::close_session(&registry, id, confirmed)
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn shutdown(state: &AppRegistry, confirmed: bool) -> Result<(), String> {
    let registry = state.0.clone();
    tokio::task::spawn_blocking(move || application::lifecycle::shutdown(&registry, confirmed))
        .await
        .map_err(|e| e.to_string())?
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ApplicationStatus {
    standalone: bool,
    running_terminals: usize,
    visible: bool,
}

fn application_status(
    app: crate::server::Host,
    state: &AppRegistry,
) -> Result<ApplicationStatus, String> {
    let mut registry = state.0.lock().map_err(|e| e.to_string())?;
    let mut running_terminals = 0;
    for session in registry.runtime.terminals.values_mut() {
        if matches!(session.status()?, Status::Running) {
            running_terminals += 1;
        }
    }
    Ok(ApplicationStatus {
        standalone: app.mode == server::Mode::Standalone,
        running_terminals,
        visible: app.connected(),
    })
}

fn defaults(services: &system::SystemServices) -> Result<(String, String), String> {
    Ok((
        std::env::var("HOME").map_err(|e| e.to_string())?,
        services.paths.default_shell(),
    ))
}

fn arg<T: serde::de::DeserializeOwned>(args: &Value, key: &str) -> Result<T, Value> {
    serde_json::from_value(args[key].clone()).map_err(|e| json!(format!("Invalid {key}: {e}")))
}
fn result<T: serde::Serialize, E: serde::Serialize>(r: Result<T, E>) -> Result<Value, Value> {
    r.map(|v| json!(v)).map_err(|e| json!(e))
}
pub async fn dispatch(
    app: server::Host,
    seq: u64,
    name: &str,
    args: Value,
) -> Result<Value, Value> {
    let peer = app.peer()?;
    let binary = args["terminalProtocol"] == wire::TERMINAL_VERSION;
    let privacy = args["inputPrivacy"] == true;
    let output = terminal_session::Channel::new(move |event| {
        if !privacy && matches!(event, terminal_session::Output::InputPrivacy { .. }) {
            return Ok(());
        }
        if binary {
            if let terminal_session::Output::Data { seq: record, bytes } = event {
                return peer.send(wire::Frame::TerminalData(seq, record, bytes));
            }
        }
        peer.send(wire::Frame::Output(seq, json!(event)))
    });
    let output = if args["windowed"] == true {
        output.windowed()
    } else {
        output
    };
    match name {
        "asset" => result(
            app.registry
                .0
                .lock()
                .unwrap()
                .plugins
                .asset(&arg::<String>(&args, "path")?),
        ),
        "reload" => {
            app.disconnect_view();
            Ok(Value::Null)
        }
        "quit" if app.mode == server::Mode::Standalone => Ok(Value::Null),
        "shutdown" if app.mode == server::Mode::Standalone => {
            Err(json!("Stop a standalone server from its CLI"))
        }
        "quit" => result(shutdown(&app.registry, arg(&args, "confirmed")?).await),
        "installed_plugins" => result(installed_plugins(&app.registry)),
        "actions" => result(actions(
            &app.services,
            &app.registry,
            arg(&args, "sessionId")?,
        )),
        "project_config" => result(project_config(
            &app.services,
            &app.registry,
            arg(&args, "id")?,
        )),
        "project_actions" => result(project_actions(
            &app.services,
            &app.registry,
            arg(&args, "id")?,
        )),
        "save_project_actions" => result(save_project_actions(
            &app.services,
            &app.registry,
            arg(&args, "id")?,
            arg(&args, "yaml")?,
        )),
        "default_actions" => result(default_actions(&app.services)),
        "default_config" => result(default_config(&app.services)),
        "save_default_actions" => result(save_default_actions(
            &app.registry,
            &app.services,
            arg(&args, "yaml")?,
        )),
        "parse_actions" => result(parse_actions(&app.registry, arg(&args, "yaml")?)),
        "format_actions" => result(format_actions(&app.registry, arg(&args, "config")?)),
        "create_project" => result(create_project(
            &app.registry,
            arg(&args, "name")?,
            arg(&args, "rootDirectory")?,
        )),
        "update_project" => result(update_project(
            &app.registry,
            arg(&args, "id")?,
            arg(&args, "name")?,
            arg(&args, "rootDirectory")?,
        )),
        "fold_project" => result(fold_project(
            &app.registry,
            arg(&args, "id")?,
            arg(&args, "collapsed")?,
        )),
        "close_project" => result(close_project(&app.registry, arg(&args, "id")?)),
        "create_tab" => result(create_tab(
            &app.services,
            &app.registry,
            arg(&args, "sessionId")?,
            arg(&args, "actionId")?,
        )),
        "create_custom_tab" => result(create_custom_tab(
            &app.registry,
            arg(&args, "sessionId")?,
            arg(&args, "name")?,
            arg(&args, "kind")?,
            arg(&args, "configVersion")?,
            arg(&args, "config")?,
        )),
        "run_external_action" => result(
            run_external_action(
                &app.services,
                app.clone(),
                &app.registry,
                arg(&args, "sessionId")?,
                arg(&args, "actionId")?,
            )
            .await,
        ),
        "set_tab_layout" => result(set_tab_layout(
            &app.registry,
            arg(&args, "id")?,
            arg(&args, "direction")?,
            arg(&args, "secondary")?,
            arg(&args, "selected")?,
            arg(&args, "ratio")?,
        )),
        "select_tab" => result(select_tab(&app.registry, arg(&args, "id")?)),
        "rename_tab" => result(rename_tab(
            &app.registry,
            arg(&args, "id")?,
            arg(&args, "name")?,
        )),
        "configure_plugin_tab" => result(configure_plugin_tab(
            &app.registry,
            arg(&args, "id")?,
            arg(&args, "config")?,
        )),
        "configure_tab" => result(configure_tab(
            &app.registry,
            arg(&args, "id")?,
            arg(&args, "config")?,
        )),
        "reorder_tab" => result(reorder_tab(
            &app.registry,
            arg(&args, "id")?,
            arg(&args, "position")?,
        )),
        "close_tab" => {
            result(close_tab(&app.registry, arg(&args, "id")?, arg(&args, "confirmed")?).await)
        }
        "open_tab" => result(open_tab(&app.registry, arg(&args, "id")?)),
        "archives" => result(archives(&app.registry)),
        "archive_tab" => {
            result(archive_tab(&app.registry, arg(&args, "id")?, arg(&args, "confirmed")?).await)
        }
        "restore_archive" => result(restore_archive(&app.registry, arg(&args, "id")?).await),
        "purge_archive" => {
            result(purge_archive(&app.registry, arg(&args, "id")?, arg(&args, "confirmed")?).await)
        }
        "prune_archives" => result(prune_archives(&app.registry, arg(&args, "confirmed")?).await),
        "sessions" => result(sessions(&app.registry)),
        "create_session" => result(create_session(
            &app.services,
            &app.registry,
            arg(&args, "name")?,
            arg(&args, "directory")?,
            arg(&args, "projectId")?,
            arg(&args, "description")?,
        )),
        "update_session" => result(update_session(
            &app.registry,
            arg(&args, "id")?,
            arg(&args, "name")?,
            arg(&args, "directory")?,
            arg(&args, "projectId")?,
            arg(&args, "description")?,
        )),
        "select_session" => result(select_session(&app.registry, arg(&args, "id")?)),
        "reorder_session" => result(reorder_session(
            &app.registry,
            arg(&args, "id")?,
            arg(&args, "position")?,
        )),
        "reorder_project" => result(reorder_project(
            &app.registry,
            arg(&args, "id")?,
            arg(&args, "position")?,
        )),
        "close_session" => {
            result(close_session(&app.registry, arg(&args, "id")?, arg(&args, "confirmed")?).await)
        }
        "shutdown" => result(shutdown(&app.registry, arg(&args, "confirmed")?).await),
        "application_status" => result(application_status(app.clone(), &app.registry)),
        "picker_create_folder" => result(core::fs::create_folder(
            &arg::<String>(&args, "folder")?,
            &arg::<String>(&args, "name")?,
        )),
        "picker_list" => result(core::fs::picker(
            &arg::<String>(&args, "folder")?,
            arg(&args, "offset")?,
            arg(&args, "showHidden")?,
            arg(&args, "directoriesOnly")?,
        )),
        "defaults" => result(defaults(&app.services)),
        "sdk_attach" => result(
            core::commands::sdk_attach(&app.registry, arg(&args, "id")?, arg(&args, "attachment")?)
                .await,
        ),
        "sdk_detach" => result(
            core::commands::sdk_detach(&app.registry, arg(&args, "id")?, arg(&args, "attachment")?)
                .await,
        ),
        "sdk_request" => result(
            core::commands::sdk_request(
                app.clone(),
                &app.registry,
                arg(&args, "id")?,
                arg(&args, "attachment")?,
                arg(&args, "request")?,
            )
            .await,
        ),
        "sdk_pty" => result(
            core::commands::sdk_pty(
                app.clone(),
                &app.registry,
                arg(&args, "id")?,
                arg(&args, "attachment")?,
                arg(&args, "request")?,
            )
            .await,
        ),
        "sdk_pty_connect" => result(
            core::commands::sdk_pty_connect(
                app.clone(),
                &app.registry,
                arg(&args, "id")?,
                arg(&args, "attachment")?,
                arg(&args, "cols")?,
                arg(&args, "rows")?,
                arg(&args, "startIfStopped")?,
                output,
            )
            .await,
        ),
        "sdk_tab_wake_pending" => result(core::interactions::sdk_tab_wake_pending(
            &app.registry,
            arg(&args, "id")?,
        )),
        "sdk_interaction" => result(
            core::interactions::sdk_interaction(
                app.clone(),
                &app.registry,
                arg(&args, "id")?,
                arg(&args, "attachment")?,
                arg(&args, "target")?,
                arg(&args, "operation")?,
                arg(&args, "args")?,
            )
            .await,
        ),
        "sdk_interaction_register" => result(core::interactions::sdk_interaction_register(
            &app.registry,
            arg(&args, "id")?,
            arg(&args, "attachment")?,
            arg(&args, "enabled")?,
            arg(&args, "hasState")?,
            arg(&args, "actions")?,
        )),
        "sdk_interaction_reply" => result(core::interactions::sdk_interaction_reply(
            &app.registry,
            arg(&args, "id")?,
            arg(&args, "attachment")?,
            arg(&args, "requestId")?,
            arg(&args, "result")?,
            arg(&args, "error")?,
        )),
        _ => Err(json!("Unknown desktop operation")),
    }
}
