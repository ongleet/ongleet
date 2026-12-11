use crate::{
    control::protocol::{Command, RpcError},
    session::{Session, SessionRegistry, Snapshot},
    terminal_session::Status,
    AppRegistry, Lifecycle,
};
use serde_json::{json, Value};
use tauri::{Emitter, Manager};

pub enum Effect {
    None,
    Show,
    Quit,
}
fn failed(error: String) -> RpcError {
    RpcError::new("operation_failed", error)
}
fn session(snapshot: &Snapshot, id: u64) -> Result<Session, RpcError> {
    snapshot
        .sessions
        .iter()
        .find(|w| w.id == id)
        .cloned()
        .ok_or_else(|| RpcError::new("not_found", "Session ID is unavailable"))
}
fn summary(registry: &mut SessionRegistry, session: &Session) -> Result<Value, RpcError> {
    let mut tabs = Vec::new();
    let mut running = 0;
    for tab in session.tabs.iter().filter(|tab| tab.is_open) {
        let status = if let Some(id) = registry
            .runtime
            .terminals
            .get(&tab.id)
            .map(|session| session.id)
        {
            let status = registry.status(id).map_err(failed)?;
            if matches!(status, Status::Running) {
                running += 1;
            }
            serde_json::to_value(status).map_err(|e| failed(e.to_string()))?
        } else {
            json!({"state": if !registry.plugins.has_runtime(&tab.kind) { "open" } else if tab.resume_on_start { "starting" } else { "stopped" }})
        };
        tabs.push(json!({"id":tab.id,"name":tab.name,"kind":tab.kind,"status":status,"codexActivity":tab.codex_activity}));
    }
    Ok(
        json!({"id":session.id,"projectId":session.project_id,"name":session.name,"description":session.description,"baseDirectory":session.base_directory,"displayOrder":session.display_order,"selectedTabId":session.selected_tab_id,"layout":session.layout(),"pullRequest":session.pull_request,"tags":session.session_tags(),"runningTerminals":running,"tabs":tabs}),
    )
}

fn interaction_error(message: String) -> RpcError {
    let error = crate::core::commands::SdkError::from(message);
    RpcError::new(error.code, error.message)
}

/// Resolve a tab's live terminal observer without holding the registry afterwards.
fn terminal_watch(
    shared: &std::sync::Arc<std::sync::Mutex<SessionRegistry>>,
    id: u64,
    running: bool,
) -> Result<std::sync::Arc<crate::terminal_session::watch::Watch>, RpcError> {
    let mut registry = shared.lock().map_err(|e| failed(e.to_string()))?;
    if !registry
        .workspace
        .sessions
        .iter()
        .flat_map(|s| &s.tabs)
        .any(|t| t.id == id)
    {
        return Err(RpcError::new("not_found", "Tab ID is unavailable"));
    }
    let terminal = registry.runtime.terminals.get_mut(&id).ok_or_else(|| {
        RpcError::new("unavailable", "Tab has no terminal runtime; open it first")
    })?;
    if running && !matches!(terminal.status().map_err(failed)?, Status::Running) {
        return Err(RpcError::new("unavailable", "Terminal is stopped"));
    }
    Ok(terminal.watch.clone())
}

#[allow(clippy::too_many_arguments)]
fn wait(
    app: &tauri::AppHandle,
    shared: &std::sync::Arc<std::sync::Mutex<SessionRegistry>>,
    id: u64,
    until: Vec<String>,
    output: Option<String>,
    lines: u16,
    after: Option<String>,
    runtime: Option<u64>,
    timeout_ms: u64,
) -> Result<Value, RpcError> {
    use crate::control_wait as waits;
    let invalid = |message: &str| RpcError::new("invalid_argument", message);
    let targets = waits::parse_targets(&until)?;
    let pattern = output.as_deref().map(waits::compile).transpose()?;
    if targets.is_empty() && pattern.is_none() {
        return Err(invalid("Supply --until STATES, --output PATTERN or both"));
    }
    if !(1..=500).contains(&lines) {
        return Err(invalid("Lines must be between 1 and 500"));
    }
    if timeout_ms == 0 || timeout_ms > waits::MAX_SLICE.as_millis() as u64 {
        return Err(invalid("A wait slice must last 1 to 20000 milliseconds"));
    }
    let after = after
        .map(|text| {
            crate::terminal_session::watch::Token::parse(&text).ok_or_else(|| {
                invalid("Malformed wait token; use the token returned by tab input, keys or wait")
            })
        })
        .transpose()?;
    let _slot = waits::Slot::acquire()?;
    let watch = terminal_watch(shared, id, false)?;
    let expected = after.map(|token| token.runtime).or(runtime);
    if expected.is_some_and(|expected| expected != watch.runtime()) {
        return Err(RpcError::new(
            "terminal_ended",
            "Terminal restarted since the token was issued; its previous runtime is gone",
        ));
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    waits::run(
        &watch,
        waits::Request {
            targets: &targets,
            pattern: pattern.as_ref(),
            after,
            deadline,
        },
        || {
            let state = crate::core::interactions::execute(
                app,
                shared,
                None,
                id,
                "state",
                json!({"lines": lines}),
            )
            .map_err(interaction_error)?;
            waits::screen_lines(&state)
                .ok_or_else(|| failed("Terminal state returned no screen lines".into()))
        },
    )
}

pub fn handle(
    app: &tauri::AppHandle,
    command: Command,
) -> Result<(Option<Value>, Effect), RpcError> {
    if matches!(command, Command::Show) {
        return Ok((None, Effect::Show));
    }
    // Socket workers must not wait on GTK: application exit joins this worker.
    let lifecycle = app.state::<Lifecycle>();
    if lifecycle
        .quitting
        .load(std::sync::atomic::Ordering::Acquire)
    {
        return Err(RpcError::new("unavailable", "Application is shutting down"));
    }
    let visible = lifecycle.visible.load(std::sync::atomic::Ordering::Acquire);
    let shared = &app.state::<AppRegistry>().0;
    if let Command::TabInteraction {
        id,
        operation,
        args,
    } = command
    {
        return crate::core::interactions::execute(app, shared, None, id, &operation, args)
            .map(|value| (Some(value), Effect::None))
            .map_err(|message| {
                let error = crate::core::commands::SdkError::from(message);
                RpcError::new(error.code, error.message)
            });
    }
    if let Command::TabKeys { id, keys } = command {
        let token = terminal_watch(shared, id, true)?.token();
        crate::core::interactions::execute(
            app,
            shared,
            None,
            id,
            "send-keys",
            json!({"keys": keys}),
        )
        .map_err(interaction_error)?;
        return Ok((
            Some(json!({"id": id, "token": token.to_string()})),
            Effect::None,
        ));
    }
    if let Command::TabWait {
        id,
        until,
        output,
        lines,
        after,
        runtime,
        timeout_ms,
    } = command
    {
        return wait(
            app, shared, id, until, output, lines, after, runtime, timeout_ms,
        )
        .map(|value| (Some(value), Effect::None));
    }
    // Lifecycle cancellation waits must release the workspace lock. Keep these
    // commands outside the short, atomic metadata dispatch below.
    let cleanup = match &command {
        Command::TabClose { id, confirmed } | Command::TabDelete { id, confirmed } => {
            let archive = matches!(&command, Command::TabDelete { .. });
            Some(
                crate::application::lifecycle::close_tab(shared, *id, *confirmed, archive)
                    .map(|_| (json!({"id": id}), Effect::None)),
            )
        }
        Command::SessionClose { id, confirmed } => Some(
            crate::application::lifecycle::close_session(shared, *id, *confirmed)
                .map(|_| (json!({"closed": id}), Effect::None)),
        ),
        Command::Quit { confirmed } => Some(
            crate::application::lifecycle::shutdown(shared, *confirmed)
                .map(|_| (json!({"quitting": true}), Effect::Quit)),
        ),
        Command::SessionPullRequest { id, target, number } => {
            let association = if target == "none" {
                if number.is_some() {
                    return Err(RpcError::new(
                        "invalid_argument",
                        "--number cannot accompany --target none",
                    ));
                }
                None
            } else {
                Some(
                    crate::core::pull_request_compat::Association::parse(target.trim(), *number)
                        .map_err(|error| RpcError::new("invalid_argument", error))?,
                )
            };
            Some(crate::application::lifecycle::run(
                shared,
                false,
                |registry| {
                    registry.ensure_session_available(*id)?;
                    let tabs = registry
                        .snapshot()
                        .sessions
                        .into_iter()
                        .find(|session| session.id == *id)
                        .ok_or("Session is unavailable")?
                        .tabs
                        .into_iter()
                        .map(|tab| tab.id)
                        .collect();
                    Ok((association, tabs))
                },
                |registry, association| {
                    let snapshot = registry.associate_session_pull_request(*id, association)?;
                    let value = snapshot
                        .sessions
                        .into_iter()
                        .find(|session| session.id == *id)
                        .ok_or("Session is unavailable")?;
                    serde_json::to_value(value)
                        .map(|value| (value, Effect::None))
                        .map_err(|error| error.to_string())
                },
            ))
        }
        _ => None,
    };
    if let Some(result) = cleanup {
        let (data, effect) = result.map_err(|message| {
            let code = if message.contains("confirmation") {
                "confirmation_required"
            } else if message == "Tab is unavailable" || message == "Session is unavailable" {
                "not_found"
            } else if message.starts_with("busy:") {
                "busy"
            } else {
                "operation_failed"
            };
            RpcError::new(code, message)
        })?;
        if matches!(effect, Effect::Quit) {
            lifecycle
                .quitting
                .store(true, std::sync::atomic::Ordering::Release);
        }
        if let Err(error) = app.emit("session-changed", json!({"settingsChanged": true})) {
            eprintln!("Session change committed; UI notification failed: {error}");
        }
        return Ok((Some(data), effect));
    }
    let mut registry = shared.lock().map_err(|e| failed(e.to_string()))?;
    let snapshot = registry.snapshot();
    let tab_id = match &command {
        Command::TabSelect { id }
        | Command::TabInput { id, .. }
        | Command::TabRename { id, .. }
        | Command::TabReorder { id, .. }
        | Command::TabOpen { id }
        | Command::TabClose { id, .. }
        | Command::TabDelete { id, .. }
        | Command::TabConfigure { id, .. } => Some(*id),
        _ => None,
    };
    if tab_id.is_some_and(|id| {
        !snapshot
            .sessions
            .iter()
            .flat_map(|s| &s.tabs)
            .any(|t| t.id == id)
    }) {
        return Err(RpcError::new("not_found", "Tab ID is unavailable"));
    }
    if let Command::ArchiveRestore { id } | Command::ArchivePurge { id, .. } = &command {
        if !registry.archive_exists(*id) {
            return Err(RpcError::new("not_found", "Archive ID is unavailable"));
        }
    }
    let settings_changed = !matches!(&command, Command::CodexActivity { .. });
    let mut changed = false;
    let effect = Effect::None;
    let data = match command {
        Command::CodexActivity {
            session_id,
            tab_id,
            launch,
        } => {
            registry
                .update_codex_activity(session_id, tab_id, &launch)
                .map_err(failed)?;
            changed = true;
            Value::Null
        }
        Command::Show => unreachable!(),
        Command::Status => {
            let mut running = 0;
            for session in registry.runtime.terminals.values_mut() {
                if matches!(session.status().map_err(failed)?, Status::Running) {
                    running += 1;
                }
            }
            json!({"pid":std::process::id(),"visible":visible,"projects":snapshot.projects.len(),"sessions":snapshot.sessions.len(),"runningTerminals":running})
        }
        Command::Quit { .. }
        | Command::SessionClose { .. }
        | Command::TabClose { .. }
        | Command::TabDelete { .. }
        | Command::SessionPullRequest { .. } => unreachable!(),
        Command::ArchiveList => {
            serde_json::to_value(registry.archives()).map_err(|error| failed(error.to_string()))?
        }
        Command::ArchiveRestore { id } => {
            registry.restore_archive(id).map_err(failed)?;
            changed = true;
            json!({"id":id,"restored":true})
        }
        Command::ArchivePurge { id, confirmed } => {
            if !confirmed {
                return Err(RpcError::new(
                    "confirmation_required",
                    "Permanent archive deletion requires --confirm",
                ));
            }
            registry.purge_archive(id, true).map_err(failed)?;
            changed = true;
            json!({"id":id,"purged":true})
        }
        Command::ArchivePrune { confirmed } => {
            if !confirmed {
                return Err(RpcError::new(
                    "confirmation_required",
                    "Archive pruning requires --confirm",
                ));
            }
            let count = registry
                .purge_expired_archives(crate::session::archives::now().map_err(failed)?)
                .map_err(failed)?;
            changed = true;
            json!({"purged":count})
        }
        Command::SessionConfig { id } => {
            serde_json::to_value(session(&snapshot, id)?).map_err(|e| failed(e.to_string()))?
        }
        Command::SessionConfigure {
            id,
            description,
            name,
            directory,
            project_id,
        } => {
            if description.is_none()
                && name.is_none()
                && directory.is_none()
                && project_id.is_none()
            {
                return Err(RpcError::new(
                    "invalid_argument",
                    "Supply a description, name, directory or project",
                ));
            }
            let old = session(&snapshot, id)?;
            let project_id = project_id.unwrap_or(old.project_id);
            if !snapshot.projects.iter().any(|p| p.id == project_id) {
                return Err(RpcError::new("not_found", "Project ID is unavailable"));
            }
            let next = registry
                .update_details(
                    id,
                    project_id,
                    name.unwrap_or(old.name),
                    directory.unwrap_or(old.base_directory),
                    description,
                )
                .map_err(failed)?;
            changed = true;
            serde_json::to_value(session(&next, id)?).map_err(|e| failed(e.to_string()))?
        }
        Command::SessionTagAdd {
            id,
            name,
            background,
            dot,
            priority,
        } => {
            session(&snapshot, id)?;
            let next = registry
                .add_session_tag(
                    id,
                    crate::session::SessionTag {
                        indicators: Vec::new(),
                        name,
                        background,
                        dot,
                        priority,
                    },
                )
                .map_err(|e| RpcError::new("invalid_argument", e))?;
            changed = true;
            serde_json::to_value(session(&next, id)?).map_err(|e| failed(e.to_string()))?
        }
        Command::SessionTagRemove { id, name } => {
            session(&snapshot, id)?;
            let next = registry
                .remove_session_tag(id, name)
                .map_err(|e| RpcError::new("invalid_argument", e))?;
            changed = true;
            serde_json::to_value(session(&next, id)?).map_err(|e| failed(e.to_string()))?
        }
        Command::SessionTags { id } => {
            json!({"tags": session(&snapshot, id)?.tags})
        }
        Command::SessionList => {
            let mut list = Vec::new();
            for item in &snapshot.sessions {
                list.push(summary(&mut registry, item)?);
            }
            json!({"sessions":list,"selectedId":snapshot.selected_id})
        }
        Command::SessionCreate {
            project_id,
            name,
            directory,
        } => {
            if !snapshot.projects.iter().any(|g| g.id == project_id) {
                return Err(RpcError::new("not_found", "Project ID is unavailable"));
            }
            let directory_config = app
                .state::<crate::system::SystemServices>()
                .paths
                .config_directory()
                .map_err(failed)?;
            let next = registry
                .create_from_first_action(
                    Some(project_id),
                    name,
                    directory,
                    &directory_config,
                    String::new(),
                    false,
                )
                .map_err(failed)?;
            changed = true;
            summary(
                &mut registry,
                &session(&next, next.sessions.last().expect("Created session").id)?,
            )?
        }
        Command::SessionRename { id, name } => {
            let old = session(&snapshot, id)?;
            let next = registry
                .update(id, name, old.base_directory)
                .map_err(failed)?;
            changed = true;
            summary(&mut registry, &session(&next, id)?)?
        }
        Command::SessionDirectory { id, directory } => {
            let old = session(&snapshot, id)?;
            let next = registry.update(id, old.name, directory).map_err(failed)?;
            changed = true;
            summary(&mut registry, &session(&next, id)?)?
        }
        Command::SessionMove { id, project_id } => {
            let old = session(&snapshot, id)?;
            if !snapshot.projects.iter().any(|g| g.id == project_id) {
                return Err(RpcError::new("not_found", "Project ID is unavailable"));
            }
            let next = registry
                .update_in_project(id, project_id, old.name, old.base_directory)
                .map_err(failed)?;
            changed = true;
            summary(&mut registry, &session(&next, id)?)?
        }
        Command::SessionReorder { id, position } => {
            let old = session(&snapshot, id)?;
            let target = snapshot
                .sessions
                .iter()
                .filter(|w| w.project_id == old.project_id)
                .nth(position)
                .ok_or_else(|| {
                    RpcError::new(
                        "invalid_argument",
                        "Position is outside this project's session list",
                    )
                })?
                .display_order;
            let next = registry.reorder(id, target).map_err(failed)?;
            changed = true;
            summary(&mut registry, &session(&next, id)?)?
        }
        Command::SessionSelect { id } => {
            session(&snapshot, id)?;
            let next = registry.select(id).map_err(failed)?;
            changed = true;
            summary(&mut registry, &session(&next, id)?)?
        }
        Command::TabInteraction { .. } | Command::TabKeys { .. } | Command::TabWait { .. } => {
            unreachable!()
        }
        Command::PluginList => json!({"plugins": registry.plugins.installed()}),
        Command::PluginInspect { id } => serde_json::to_value(
            registry
                .plugins
                .inspect(&id)
                .ok_or_else(|| RpcError::new("not_found", "Installed plugin not found"))?,
        )
        .map_err(|e| failed(e.to_string()))?,
        Command::PluginInstall { path, replace } => {
            let tabs: Vec<_> = snapshot
                .sessions
                .iter()
                .flat_map(|s| s.tabs.clone())
                .collect();
            let installed = registry
                .plugins
                .install(std::path::Path::new(&path), replace, &tabs)
                .map_err(|e| {
                    if e.starts_with("busy:") {
                        RpcError::new("busy", e)
                    } else {
                        RpcError::new("invalid_argument", e)
                    }
                })?;
            let _ = app.emit("plugins-changed", ());
            serde_json::to_value(installed).map_err(|e| failed(e.to_string()))?
        }
        Command::PluginRemove { id } => {
            let tabs: Vec<_> = snapshot
                .sessions
                .iter()
                .flat_map(|s| s.tabs.clone())
                .collect();
            registry.plugins.remove(&id, &tabs).map_err(|e| {
                if e.starts_with("busy:") {
                    RpcError::new("busy", e)
                } else {
                    failed(e)
                }
            })?;
            let _ = app.emit("plugins-changed", ());
            json!({"removed": id})
        }
        Command::TabCreateKind {
            session_id,
            kind,
            name,
            config,
        } => {
            let manifest = registry
                .plugins
                .manifest(&kind)
                .ok_or_else(|| RpcError::new("not_found", "Plugin unavailable"))?;
            let updated = registry
                .create_plugin_tab(
                    session_id,
                    name.unwrap_or_else(|| manifest["label"].as_str().unwrap_or(&kind).to_string()),
                    kind,
                    manifest["configVersion"].as_u64().unwrap() as u32,
                    config,
                )
                .map_err(failed)?;
            changed = true;
            serde_json::to_value(updated).map_err(|e| failed(e.to_string()))?
        }
        Command::TabTypes => crate::plugins::catalog::with_manifests(registry.plugins.manifests()),
        Command::TabActions { session_id } => {
            let session = session(&snapshot, session_id)?;
            let directory = app
                .state::<crate::system::SystemServices>()
                .paths
                .config_directory()
                .map_err(failed)?;
            let actions: Vec<_> = crate::actions::load_project_with_catalog(
                &registry.plugins,
                &app.state::<crate::system::SystemServices>(),
                &directory,
                session.project_id,
            )
            .map_err(failed)?
            .into_iter()
            .filter(|action| {
                registry
                    .plugins
                    .available(&action.kind, action.config_version)
            })
            .collect();
            json!({"sessionId": session_id, "projectId": session.project_id, "actions": actions})
        }
        Command::TabList { session_id } => {
            let session = session(&snapshot, session_id)?;
            let observed = summary(&mut registry, &session)?;
            let mut tabs = Vec::new();
            for tab in &session.tabs {
                let mut value = serde_json::to_value(tab).map_err(|e| failed(e.to_string()))?;
                value["status"] = observed["tabs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|item| item["id"] == tab.id)
                    .map(|item| item["status"].clone())
                    .unwrap_or_else(|| json!({"state": "closed"}));
                tabs.push(value);
            }
            json!({"tabs": tabs, "selectedTabId": session.selected_tab_id})
        }
        Command::TabCreate {
            session_id,
            action_id,
            name,
            config,
        } => {
            let session = session(&snapshot, session_id)?;
            let directory = app
                .state::<crate::system::SystemServices>()
                .paths
                .config_directory()
                .map_err(failed)?;
            let action = crate::actions::load_project_with_catalog(
                &registry.plugins,
                &app.state::<crate::system::SystemServices>(),
                &directory,
                session.project_id,
            )
            .map_err(failed)?
            .into_iter()
            .find(|a| a.id == action_id)
            .ok_or_else(|| RpcError::new("not_found", "Action is unavailable"))?;
            let updated = registry
                .create_plugin_tab(
                    session_id,
                    name.unwrap_or(action.name),
                    action.kind,
                    action.config_version,
                    config.unwrap_or(action.config),
                )
                .map_err(failed)?;
            changed = true;
            serde_json::to_value(updated).map_err(|e| failed(e.to_string()))?
        }
        Command::TabInput { id, text, enter } => {
            registry
                .ensure_agent_input_ready(id)
                .map_err(|message| RpcError::new("unavailable", message))?;
            // Captured before writing: later state changes are ordered after it.
            let token = registry
                .runtime
                .terminals
                .get(&id)
                .map(|terminal| terminal.watch.token().to_string());
            let control_keys = text
                .bytes()
                .any(|byte| (byte < 32 && !matches!(byte, b'\n' | b'\r' | b'\t')) || byte == 127);
            if registry.is_codex_tab(id).map_err(failed)? && !control_keys {
                // Codex must receive a negotiated bracketed paste, rather than
                // interpreting a large prompt as thousands of individual keys.
                drop(registry);
                crate::core::interactions::execute(
                    app,
                    shared,
                    None,
                    id,
                    "send-text",
                    json!({"text": text, "enter": enter}),
                )
                .map_err(|message| {
                    let error = crate::core::commands::SdkError::from(message);
                    RpcError::new(error.code, error.message)
                })?;
                return Ok((Some(json!({"id": id, "token": token})), Effect::None));
            }
            let bytes = text.into_bytes();
            if bytes.len() + usize::from(enter) > 8192 {
                return Err(RpcError::new(
                    "limit_exceeded",
                    "Input exceeds 8 KiB including Enter",
                ));
            }
            let terminal = registry
                .runtime
                .terminals
                .get_mut(&id)
                .ok_or_else(|| RpcError::new("unavailable", "Tab has no running terminal"))?;
            if !matches!(terminal.status().map_err(failed)?, Status::Running) {
                return Err(RpcError::new("unavailable", "Terminal is stopped"));
            }
            let result = terminal
                .queue_text(bytes, enter)
                .map_err(|error| RpcError::new("busy", error))?;
            // Never hold the registry while waiting for a blocked PTY writer.
            drop(registry);
            result
                .recv_timeout(std::time::Duration::from_secs(5))
                .map_err(|error| match error {
                    std::sync::mpsc::RecvTimeoutError::Timeout => RpcError::new(
                        "timeout",
                        "PTY write timed out; input may still arrive. Inspect the terminal before retrying",
                    ),
                    _ => failed(error.to_string()),
                })?
                .map_err(failed)?;
            return Ok((Some(json!({"id": id, "token": token})), Effect::None));
        }
        Command::SessionLayout {
            id,
            direction,
            secondary,
            selected,
            ratio,
        } => {
            registry
                .set_tab_layout(id, direction, secondary, selected, ratio)
                .map_err(failed)?;
            changed = true;
            json!({"id": id})
        }
        Command::TabSelect { id } => {
            registry.select_tab(id).map_err(failed)?;
            changed = true;
            json!({"id": id})
        }
        Command::TabRename { id, name } => {
            registry.rename_tab(id, name).map_err(failed)?;
            changed = true;
            json!({"id": id})
        }
        Command::TabReorder { id, position } => {
            registry.reorder_tab(id, position).map_err(failed)?;
            changed = true;
            json!({"id": id})
        }
        Command::TabOpen { id } => {
            registry.open_tab(id).map_err(failed)?;
            changed = true;
            json!({"id": id})
        }
        Command::TabConfigure { id, config } => {
            registry.configure_plugin_tab(id, config).map_err(failed)?;
            changed = true;
            json!({"id": id})
        }
        Command::ProjectConfig { id } => {
            let project = registry
                .project(id)
                .map_err(|_| RpcError::new("not_found", "Project ID is unavailable"))?;
            let directory = app
                .state::<crate::system::SystemServices>()
                .paths
                .config_directory()
                .map_err(failed)?;
            let yaml = crate::actions::read_project_yaml_with(
                &app.state::<crate::system::SystemServices>(),
                &directory,
                id,
            )
            .map_err(failed)?;
            json!({"project": project, "yaml": yaml})
        }
        Command::ProjectConfigure { id, yaml } => {
            registry
                .project(id)
                .map_err(|_| RpcError::new("not_found", "Project ID is unavailable"))?;
            let directory = app
                .state::<crate::system::SystemServices>()
                .paths
                .config_directory()
                .map_err(failed)?;
            crate::actions::save_project_yaml_with_catalog(
                &registry.plugins,
                app.state::<crate::system::SystemServices>().files.as_ref(),
                &directory,
                id,
                &yaml,
            )
            .map_err(failed)?;
            changed = true;
            json!({"id": id})
        }
        Command::ProjectList => json!({"projects":snapshot.projects}),
        Command::ProjectCreate { name, root } => {
            let next = registry.create_project(name, root).map_err(failed)?;
            changed = true;
            serde_json::to_value(next.projects.last().unwrap())
                .map_err(|e| failed(e.to_string()))?
        }
        Command::ProjectRename { id, name } => {
            let old = snapshot
                .projects
                .iter()
                .find(|g| g.id == id)
                .ok_or_else(|| RpcError::new("not_found", "Project ID is unavailable"))?;
            registry
                .update_project(id, name, old.root_directory.clone())
                .map_err(failed)?;
            changed = true;
            serde_json::to_value(registry.project(id).map_err(failed)?)
                .map_err(|e| failed(e.to_string()))?
        }
        Command::ProjectDirectory { id, directory } => {
            let old = snapshot
                .projects
                .iter()
                .find(|g| g.id == id)
                .ok_or_else(|| RpcError::new("not_found", "Project ID is unavailable"))?;
            registry
                .update_project(id, old.name.clone(), directory)
                .map_err(failed)?;
            changed = true;
            serde_json::to_value(registry.project(id).map_err(failed)?)
                .map_err(|e| failed(e.to_string()))?
        }
        Command::ProjectFold { id, collapsed } => {
            if !snapshot.projects.iter().any(|g| g.id == id) {
                return Err(RpcError::new("not_found", "Project ID is unavailable"));
            }
            registry.fold_project(id, collapsed).map_err(failed)?;
            changed = true;
            serde_json::to_value(registry.project(id).map_err(failed)?)
                .map_err(|e| failed(e.to_string()))?
        }
        Command::ProjectClose { id } => {
            if !snapshot.projects.iter().any(|g| g.id == id) {
                return Err(RpcError::new("not_found", "Project ID is unavailable"));
            }
            registry.close_project(id).map_err(failed)?;
            changed = true;
            json!({"closed":id})
        }
    };
    drop(registry);
    if changed {
        if let Err(error) = app.emit(
            "session-changed",
            json!({ "settingsChanged": settings_changed }),
        ) {
            eprintln!("Session change committed; UI notification failed: {error}");
        }
    }
    Ok((Some(data), effect))
}
