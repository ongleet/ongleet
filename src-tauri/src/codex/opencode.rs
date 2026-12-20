use super::*;
use crate::system::SystemServices;

/// Keep the plugin outside the project. OpenCode loads it in this TUI only.
pub(super) fn configure(
    system: &SystemServices,
    path: &Path,
    extra: &[String],
) -> Result<String, String> {
    for arg in extra {
        if matches!(
            arg.split('=').next(),
            Some("--session" | "-s" | "--continue" | "-c" | "--prompt" | "-p" | "--server")
        ) {
            return Err(format!(
                "{} conflicts with managed OpenCode restoration",
                arg.split('=').next().unwrap()
            ));
        }
    }
    let mut config: serde_json::Map<String, serde_json::Value> = serde_json::from_str(
        &std::env::var("OPENCODE_CLI_CONFIG_CONTENT").unwrap_or_else(|_| "{}".into()),
    )
    .map_err(|e| format!("Invalid OPENCODE_CLI_CONFIG_CONTENT: {e}"))?;
    let plugins = config
        .entry("plugins")
        .or_insert_with(|| serde_json::json!([]))
        .as_array_mut()
        .ok_or("Expected an OpenCode plugins list")?;
    let directory = path
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("ongleet-activity");
    system
        .files
        .private_directory(&directory, true)
        .map_err(|e| e.to_string())?;
    write_private(
        system,
        &directory.join("tui.ts"),
        include_bytes!("opencode.mjs"),
    )?;
    let plugin = serde_json::json!(directory);
    if !plugins.contains(&plugin) {
        plugins.push(plugin);
    }
    Ok(serde_json::Value::Object(config).to_string())
}

pub(super) fn args(state: &State, extra: &[String]) -> Vec<String> {
    let mut args = vec!["--standalone".into()];
    if let Some(id) = &state.conversation {
        args.extend(["--session".into(), id.clone()]);
    }
    args.extend_from_slice(extra);
    args
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    session: Option<String>,
    activity: Activity,
    completed: u64,
}

/// The TUI sends coalesced snapshots, so even a short turn can signal completion.
pub(super) fn record(
    system: &SystemServices,
    path: &Path,
    launch: &str,
    input: impl Read,
) -> Result<(), String> {
    let snapshot: Snapshot =
        serde_json::from_reader(input.take(1024)).map_err(|e| e.to_string())?;
    if snapshot
        .session
        .as_ref()
        .is_some_and(|id| !id.starts_with("ses_") || !valid_id(id))
        || matches!(snapshot.activity, Activity::Starting | Activity::Stopped)
        || (snapshot.session.is_none() && snapshot.activity != Activity::Idle)
    {
        return Err("Invalid OpenCode session status".into());
    }
    let changed = locked_for(system, path, std::time::Duration::from_millis(500), || {
        let mut state = read_state(path)?;
        if state.launch != launch || state.activity == Activity::Stopped {
            return Ok(false);
        }
        state.conversation = snapshot.session;
        state.activity = snapshot.activity;
        state.completed_turns = state.completed_turns.max(snapshot.completed);
        write_state(system, path, &state)?;
        Ok(true)
    })?;
    if changed {
        report_activity(system, launch);
    }
    Ok(())
}
