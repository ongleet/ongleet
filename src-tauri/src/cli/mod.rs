use crate::control::{
    client, paths,
    protocol::{Command, Response, RpcError},
};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    time::{Duration, Instant},
};

mod help;
mod output;

#[derive(Debug)]
pub enum Invocation {
    Help(String),
    Request(Command),
    Start(Option<PathBuf>),
    /// Repeats bounded server slices of a `TabWait` until the overall timeout.
    Wait(Command, Duration),
}

const DEFAULT_WAIT: u64 = 600;
const MAX_WAIT: u64 = 86_400;
const MAX_KEYS: usize = 32;
fn invalid(message: impl Into<String>) -> RpcError {
    RpcError::new("invalid_argument", message)
}
fn positive(value: &str) -> Result<u64, RpcError> {
    value
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| invalid("IDs must be positive integers"))
}
fn absolute(value: String) -> Result<String, RpcError> {
    let path = PathBuf::from(value);
    let path = if path.is_absolute() {
        path
    } else {
        std::env::current_dir()
            .map_err(|e| invalid(e.to_string()))?
            .join(path)
    };
    path.into_os_string()
        .into_string()
        .map_err(|_| invalid("Directory must be valid UTF-8"))
}

pub fn parse(args: Vec<String>) -> Result<Invocation, RpcError> {
    let session = std::env::var_os("ONGLEET_SESSION_ID");
    let project = std::env::var_os("ONGLEET_PROJECT_ID");
    let tab = std::env::var_os("ONGLEET_TAB_ID");
    parse_with_context(
        args,
        session.as_ref().map(|s| s.to_string_lossy()).as_deref(),
        project.as_ref().map(|s| s.to_string_lossy()).as_deref(),
        tab.as_ref().map(|s| s.to_string_lossy()).as_deref(),
    )
}

fn parse_with_context(
    args: Vec<String>,
    session: Option<&str>,
    project: Option<&str>,
    tab: Option<&str>,
) -> Result<Invocation, RpcError> {
    let mut args = args;
    if args.first().is_some_and(|arg| arg == "--json") {
        args.remove(0);
    }
    if args.is_empty() || args == ["--help"] || args == ["-h"] {
        return Ok(Invocation::Help(help::render(&[])?));
    }
    // Only recognize help in the command prefix: option values may literally be "-h".
    if let Some(index) = args
        .iter()
        .take(3)
        .position(|arg| arg == "--help" || arg == "-h")
    {
        if index != args.len() - 1 {
            return Err(invalid(
                "Help must follow the resource or command, without extra arguments",
            ));
        }
        return Ok(Invocation::Help(help::render(&args[..index])?));
    }
    if args.len() < 2 {
        return Err(invalid("Expected a resource and command; use --help"));
    }
    let resource = args[0].as_str();
    let verb = args[1].as_str();
    if resource == "plugin" {
        let mut tail: Vec<_> = args[2..]
            .iter()
            .filter(|s| s.as_str() != "--json")
            .cloned()
            .collect();
        let command = match verb {
            "list" if tail.is_empty() => Command::PluginList,
            "inspect" | "remove" if tail.len() == 1 => {
                let id = tail.remove(0);
                if verb == "inspect" {
                    Command::PluginInspect { id }
                } else {
                    Command::PluginRemove { id }
                }
            }
            "install" if tail.len() == 1 || (tail.len() == 2 && tail[1] == "--replace") => {
                let path = tail.remove(0);
                if !PathBuf::from(&path).is_absolute() {
                    return Err(invalid("Package path must be absolute"));
                }
                Command::PluginInstall {
                    path,
                    replace: !tail.is_empty(),
                }
            }
            _ => {
                return Err(invalid(
                    "Use plugin install PATH [--replace], list, inspect ID or remove ID",
                ))
            }
        };
        return Ok(Invocation::Request(command));
    }
    if resource == "room" {
        return room(verb, &args[2..], tab).map(Invocation::Request);
    }
    let needs_id = matches!(
        (resource, verb),
        (
            "tab",
            "select"
                | "rename"
                | "reorder"
                | "open"
                | "close"
                | "delete"
                | "archive"
                | "configure"
                | "input"
                | "keys"
                | "wait"
                | "capabilities"
                | "state"
                | "invoke"
        ) | (
            "session",
            "layout"
                | "rename"
                | "directory"
                | "move"
                | "reorder"
                | "select"
                | "close"
                | "archive"
                | "config"
                | "configure"
                | "pull-request"
                | "tags"
                | "tag-add"
                | "tag-remove"
        ) | (
            "project",
            "rename" | "directory" | "fold" | "unfold" | "close" | "config" | "configure"
        )
    );
    let needs_id = needs_id || matches!((resource, verb), ("archive", "restore" | "purge"));
    let mut offset = 2;
    let id = if needs_id {
        let id = positive(args.get(2).ok_or_else(|| invalid("Missing target ID"))?)?;
        offset = 3;
        id
    } else {
        0
    };
    let action = if (resource, verb) == ("tab", "invoke") {
        let value = args
            .get(offset)
            .ok_or_else(|| invalid("Missing action name"))?
            .clone();
        if ["state", "capabilities", "list"].contains(&value.as_str()) {
            return Err(RpcError::new(
                "unsupported_operation",
                "Reserved interaction name",
            ));
        }
        if value.starts_with("--") {
            return Err(invalid("Missing action name"));
        }
        offset += 1;
        Some(value)
    } else {
        None
    };
    if (resource, verb) == ("tab", "keys") {
        let keys: Vec<String> = args[offset..]
            .iter()
            .filter(|arg| arg.as_str() != "--json")
            .cloned()
            .collect();
        if keys.is_empty() || keys.len() > MAX_KEYS {
            return Err(invalid(format!("Supply 1 to {MAX_KEYS} key names")));
        }
        if let Some(key) = keys.iter().find(|key| key.is_empty() || key.len() > 32) {
            return Err(invalid(format!("Invalid key name: {key:?}")));
        }
        return Ok(Invocation::Request(Command::TabKeys { id, keys }));
    }
    let mut options = BTreeMap::new();
    let mut confirmed = false;
    let mut enter = false;
    while offset < args.len() {
        let key = &args[offset];
        if key == "--json" {
            offset += 1;
            continue;
        }
        if key == "--enter" {
            if enter || (resource, verb) != ("tab", "input") {
                return Err(invalid("--enter is allowed once, only for tab input"));
            }
            enter = true;
            offset += 1;
            continue;
        }
        if key == "--confirm" {
            if confirmed {
                return Err(invalid("Duplicate --confirm"));
            }
            confirmed = true;
            offset += 1;
            continue;
        }
        if !key.starts_with("--") {
            return Err(invalid(format!("Unexpected argument: {key}")));
        }
        let value = args
            .get(offset + 1)
            .ok_or_else(|| invalid(format!("Missing value for {key}")))?;
        if value.starts_with("--") && key != "--text" && key != "--output" {
            return Err(invalid(format!("Missing value for {key}")));
        }
        if options.insert(key.clone(), value.clone()).is_some() {
            return Err(invalid(format!("Duplicate option: {key}")));
        }
        offset += 2;
    }
    if confirmed
        && !matches!(
            (resource, verb),
            ("session", "close" | "archive")
                | ("tab", "close" | "delete" | "archive")
                | ("archive", "purge" | "prune")
                | ("app", "quit")
        )
    {
        return Err(invalid(
            "--confirm applies only to tab close/delete/archive, session close/archive, archive purge/prune or app quit",
        ));
    }
    let context = match (resource, verb) {
        ("tab", "list" | "actions" | "create") => {
            Some(("--session", "ONGLEET_SESSION_ID", session))
        }
        ("session", "create") => Some(("--project", "ONGLEET_PROJECT_ID", project)),
        _ => None,
    };
    if let Some((option, variable, fallback)) = context {
        if !options.contains_key(option) {
            let value = fallback.ok_or_else(|| {
                invalid(format!(
                    "Required option: {option} (or {variable} inside a Ongleet terminal)"
                ))
            })?;
            positive(value).map_err(|_| invalid(format!("{variable} must be a positive integer; pass {option} explicitly to override it")))?;
            options.insert(option.into(), value.into());
        }
    }
    let creating_kind = options.contains_key("--kind");
    let mut take = |key: &str| {
        options
            .remove(key)
            .ok_or_else(|| invalid(format!("Required option: {key}")))
    };
    let command = match (resource, verb) {
        ("session", "tag-add") => Command::SessionTagAdd {
            id,
            name: take("--name")?,
            background: options.remove("--background"),
            dot: options.remove("--dot"),
            priority: options
                .remove("--priority")
                .map(|v| {
                    v.parse::<i32>()
                        .map_err(|_| invalid("Priority must be a 32-bit integer"))
                })
                .transpose()?
                .unwrap_or(0),
        },
        ("session", "tag-remove") => Command::SessionTagRemove {
            id,
            name: take("--name")?,
        },
        ("session", "tags") => Command::SessionTags { id },
        ("session", "config") => Command::SessionConfig { id },
        ("session", "configure") => {
            let description = options.remove("--description");
            let name = options.remove("--name");
            let directory = options.remove("--directory").map(absolute).transpose()?;
            let project_id = options
                .remove("--project")
                .map(|v| positive(&v))
                .transpose()?;
            if description.is_none()
                && name.is_none()
                && directory.is_none()
                && project_id.is_none()
            {
                return Err(invalid(
                    "Supply --description, --name, --directory or --project",
                ));
            }
            Command::SessionConfigure {
                id,
                description,
                name,
                directory,
                project_id,
            }
        }
        ("session", "pull-request") => Command::SessionPullRequest {
            id,
            target: take("--target")?,
            number: options
                .remove("--number")
                .map(|v| positive(&v))
                .transpose()?,
        },
        ("session", "list") => Command::SessionList,
        ("session", "create") => {
            let project_id = positive(&take("--project")?)?;
            let name = take("--name")?;
            let directory = options
                .remove("--directory")
                .map(absolute)
                .transpose()?
                .unwrap_or_default();
            Command::SessionCreate {
                project_id,
                name,
                directory,
            }
        }
        ("session", "rename") => Command::SessionRename {
            id,
            name: take("--name")?,
        },
        ("session", "directory") => Command::SessionDirectory {
            id,
            directory: absolute(take("--directory")?)?,
        },
        ("session", "move") => Command::SessionMove {
            id,
            project_id: positive(&take("--project")?)?,
        },
        ("session", "reorder") => Command::SessionReorder {
            id,
            position: take("--position")?
                .parse()
                .map_err(|_| invalid("Position must be a nonnegative integer"))?,
        },
        ("session", "select") => Command::SessionSelect { id },
        ("archive", "list") => Command::ArchiveList,
        ("archive", "restore") => Command::ArchiveRestore { id },
        ("archive", "purge") => Command::ArchivePurge { id, confirmed },
        ("archive", "prune") => Command::ArchivePrune { confirmed },
        ("session", "close" | "archive") => Command::SessionClose { id, confirmed },
        ("tab", "capabilities" | "state" | "invoke") => {
            let args = options
                .remove("--args")
                .map(|text| {
                    serde_json::from_str(&text)
                        .map_err(|e| invalid(format!("Invalid JSON arguments: {e}")))
                })
                .transpose()?
                .unwrap_or_else(|| serde_json::json!({}));
            if verb == "capabilities" && args != serde_json::json!({}) {
                return Err(invalid("capabilities accepts no arguments"));
            }
            Command::TabInteraction {
                id,
                operation: action.unwrap_or_else(|| verb.into()),
                args,
            }
        }
        ("tab", "types") => Command::TabTypes,
        ("tab", "actions") => Command::TabActions {
            session_id: positive(&take("--session")?)?,
        },
        ("tab", "list") => Command::TabList {
            session_id: positive(&take("--session")?)?,
        },
        ("tab", "create") if creating_kind => Command::TabCreateKind {
            session_id: positive(&take("--session")?)?,
            kind: take("--kind")?,
            name: options.remove("--name"),
            config: serde_json::from_str(
                &options.remove("--config").unwrap_or_else(|| "{}".into()),
            )
            .map_err(|e| invalid(e.to_string()))?,
        },
        ("tab", "create") => Command::TabCreate {
            session_id: positive(&take("--session")?)?,
            action_id: take("--action")?,
            name: options.remove("--name"),
            config: options
                .remove("--config")
                .map(|text| {
                    serde_json::from_str(&text)
                        .map_err(|e| invalid(format!("Invalid JSON configuration: {e}")))
                })
                .transpose()?,
        },
        ("tab", "input") => {
            let text = take("--text")?;
            if text.len() + usize::from(enter) > 8192 {
                return Err(invalid("Input exceeds 8 KiB including Enter"));
            }
            Command::TabInput { id, text, enter }
        }
        ("tab", "wait") => {
            let until: Vec<String> = options
                .remove("--until")
                .map(|value| value.split(',').map(|s| s.trim().to_string()).collect())
                .unwrap_or_default();
            if until.iter().any(String::is_empty) {
                return Err(invalid("--until takes a comma-separated list of states"));
            }
            let output = options.remove("--output");
            if until.is_empty() && output.is_none() {
                return Err(invalid("Supply --until STATES, --output PATTERN or both"));
            }
            let lines = options
                .remove("--lines")
                .map(|v| {
                    v.parse::<u16>()
                        .ok()
                        .filter(|n| (1..=500).contains(n))
                        .ok_or_else(|| invalid("Lines must be between 1 and 500"))
                })
                .transpose()?
                .unwrap_or(50);
            let timeout = options
                .remove("--timeout")
                .map(|v| {
                    v.parse::<u64>()
                        .ok()
                        .filter(|n| (1..=MAX_WAIT).contains(n))
                        .ok_or_else(|| invalid(format!("Timeout must be 1 to {MAX_WAIT} seconds")))
                })
                .transpose()?
                .unwrap_or(DEFAULT_WAIT);
            let after = options.remove("--after");
            if let Some(key) = options.keys().next() {
                return Err(invalid(format!("Unknown option: {key}")));
            }
            return Ok(Invocation::Wait(
                Command::TabWait {
                    id,
                    until,
                    output,
                    lines,
                    after,
                    runtime: None,
                    timeout_ms: 0,
                },
                Duration::from_secs(timeout),
            ));
        }
        ("session", "layout") => Command::SessionLayout {
            id,
            direction: match take("--direction")?.as_str() {
                "none" => None,
                "right" => Some("right".into()),
                "below" => Some("below".into()),
                _ => return Err(invalid("Direction must be none, right or below")),
            },
            secondary: serde_json::from_str(&take("--secondary")?)
                .map_err(|e| invalid(format!("Invalid tab ID array: {e}")))?,
            selected: options
                .remove("--selected")
                .map(|v| positive(&v))
                .transpose()?,
            ratio: options
                .remove("--ratio")
                .map(|v| v.parse::<f64>().map_err(|_| invalid("Invalid ratio")))
                .transpose()?
                .unwrap_or(0.5),
        },
        ("tab", "select") => Command::TabSelect { id },
        ("tab", "rename") => Command::TabRename {
            id,
            name: take("--name")?,
        },
        ("tab", "reorder") => Command::TabReorder {
            id,
            position: take("--position")?
                .parse()
                .map_err(|_| invalid("Position must be a nonnegative integer"))?,
        },
        ("tab", "open") => Command::TabOpen { id },
        ("tab", "close") => Command::TabClose { id, confirmed },
        ("tab", "delete" | "archive") => Command::TabDelete { id, confirmed },
        ("tab", "configure") => Command::TabConfigure {
            id,
            config: serde_json::from_str(&take("--config")?)
                .map_err(|e| invalid(format!("Invalid JSON configuration: {e}")))?,
        },
        ("project", "config") => Command::ProjectConfig { id },
        ("project", "configure") => {
            use std::io::Read;
            let path = take("--file")?;
            let mut yaml = String::new();
            std::fs::File::open(&path)
                .map_err(|e| invalid(format!("Cannot read {path}: {e}")))?
                .take(64 * 1024 + 1)
                .read_to_string(&mut yaml)
                .map_err(|e| invalid(format!("Cannot read {path}: {e}")))?;
            if yaml.len() > 64 * 1024 {
                return Err(invalid("Configuration exceeds 64 KiB"));
            }
            Command::ProjectConfigure { id, yaml }
        }
        ("project", "list") => Command::ProjectList,
        ("project", "create") => Command::ProjectCreate {
            name: take("--name")?,
            root: absolute(take("--root")?)?,
        },
        ("project", "rename") => Command::ProjectRename {
            id,
            name: take("--name")?,
        },
        ("project", "directory") => Command::ProjectDirectory {
            id,
            directory: absolute(take("--directory")?)?,
        },
        ("project", "fold") => Command::ProjectFold {
            id,
            collapsed: true,
        },
        ("project", "unfold") => Command::ProjectFold {
            id,
            collapsed: false,
        },
        ("project", "close") => Command::ProjectClose { id },
        ("app", "show") => Command::Show,
        ("app", "status") => Command::Status,
        ("app", "quit") => Command::Quit { confirmed },
        ("app", "start") => {
            let executable = options.remove("--executable").map(PathBuf::from);
            if !options.is_empty() {
                return Err(invalid("Unknown start option"));
            }
            return Ok(Invocation::Start(executable));
        }
        _ => return Err(invalid("Unknown command; use --help")),
    };
    if let Some(key) = options.keys().next() {
        return Err(invalid(format!("Unknown option: {key}")));
    }
    Ok(Invocation::Request(command))
}

/// Meeting-room shortcuts translate to the room tab's declared interactions;
/// the caller's own tab comes from ONGLEET_TAB_ID so it never receives its message.
fn room(verb: &str, args: &[String], context: Option<&str>) -> Result<Command, RpcError> {
    let mut args = args.iter();
    let id = positive(args.next().ok_or_else(|| invalid("Missing room tab ID"))?)?;
    let mut options = BTreeMap::new();
    while let Some(key) = args.next() {
        // Option values are literal: message text may itself start with "--".
        if key == "--json" {
            continue;
        }
        if !key.starts_with("--") {
            return Err(invalid(format!("Unexpected argument: {key}")));
        }
        let value = args
            .next()
            .ok_or_else(|| invalid(format!("Missing value for {key}")))?;
        if options.insert(key.as_str(), value.clone()).is_some() {
            return Err(invalid(format!("Duplicate option: {key}")));
        }
    }
    let number = |value: String, name: &str| {
        value
            .parse::<u64>()
            .map_err(|_| invalid(format!("{name} must be a nonnegative integer")))
    };
    let caller = |explicit: Option<String>, required: bool| -> Result<Option<u64>, RpcError> {
        match explicit {
            Some(value) if value == "none" && !required => Ok(None),
            Some(value) => positive(&value).map(Some),
            None => match context {
                Some(value) => positive(value).map(Some).map_err(|_| {
                    invalid("ONGLEET_TAB_ID must be a positive integer; pass the tab explicitly")
                }),
                None if required => Err(invalid(
                    "Required option: --tab (or ONGLEET_TAB_ID inside a Ongleet terminal)",
                )),
                None => Ok(None),
            },
        }
    };
    let (operation, arguments) = match verb {
        "post" => {
            let text = options
                .remove("--text")
                .ok_or_else(|| invalid("Required option: --text"))?;
            if text.trim().is_empty() || text.trim().len() > 4096 {
                return Err(invalid("Message text must contain 1 to 4096 UTF-8 bytes"));
            }
            let mut arguments = serde_json::json!({ "text": text });
            if let Some(from) = caller(options.remove("--from"), false)? {
                arguments["fromTabId"] = from.into();
            }
            ("post", arguments)
        }
        "read" => {
            let mut arguments = serde_json::json!({});
            if let Some(after) = options.remove("--after") {
                arguments["after"] = number(after, "--after")?.into();
            }
            if let Some(limit) = options.remove("--limit") {
                let limit = number(limit, "--limit")?;
                if !(1..=100).contains(&limit) {
                    return Err(invalid("--limit must be between 1 and 100"));
                }
                arguments["limit"] = limit.into();
            }
            ("state", arguments)
        }
        "join" | "leave" => {
            let tab = caller(options.remove("--tab"), true)?.unwrap();
            let operation = if verb == "join" {
                "subscribe"
            } else {
                "unsubscribe"
            };
            (operation, serde_json::json!({ "tabId": tab }))
        }
        _ => {
            return Err(invalid(
                "Use room post, read, join or leave; see ongleet room --help",
            ))
        }
    };
    if let Some(key) = options.keys().next() {
        return Err(invalid(format!("Unknown option: {key}")));
    }
    Ok(Command::TabInteraction {
        id,
        operation: operation.into(),
        args: arguments,
    })
}

fn execute(
    system: &crate::system::SystemServices,
    invocation: Invocation,
) -> Result<Response, RpcError> {
    let data = system
        .paths
        .data_directory(paths::APPLICATION_ID)
        .map_err(|e| RpcError::new("unavailable", e))?;
    let socket = system
        .paths
        .control_endpoint(&data)
        .map_err(|e| RpcError::new("permission_denied", e))?;
    match invocation {
        Invocation::Help(_) => unreachable!(),
        Invocation::Request(command) => client::call(system.transport.as_ref(), &socket, command),
        Invocation::Wait(command, timeout) => {
            wait(
                timeout,
                |command, slice| {
                    // Screen reads may add the five-second interaction deadline.
                    client::call_with_timeout(
                        system.transport.as_ref(),
                        &socket,
                        command,
                        slice + Duration::from_secs(10),
                    )
                },
                command,
            )
        }
        Invocation::Start(executable) => {
            match client::call(system.transport.as_ref(), &socket, Command::Status) {
                Ok(response) => return Ok(response),
                Err(error) if error.code == "unavailable" => {}
                Err(error) => return Err(error),
            }
            let executable = if let Some(path) = executable {
                path
            } else {
                system
                    .paths
                    .sibling_executable("ongleet-gui")
                    .map_err(|e| RpcError::new("operation_failed", e))?
            };
            let mut child = system
                .processes
                .spawn(
                    crate::system::ProcessLaunch {
                        executable,
                        ..Default::default()
                    },
                    crate::system::ProcessMode::Detached,
                )
                .map_err(|e| {
                    RpcError::new("operation_failed", format!("Cannot start application: {e}"))
                })?
                .child;
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                match client::call(system.transport.as_ref(), &socket, Command::Status) {
                    Ok(response) => return Ok(response),
                    Err(error) if error.code == "unavailable" => {}
                    Err(error) => return Err(error),
                }
                if let Some(status) = child
                    .try_wait()
                    .map_err(|e| RpcError::new("operation_failed", e.to_string()))?
                {
                    return Err(RpcError::new("operation_failed",format!("Application exited before becoming available: {status}. Run the GUI executable directly for startup diagnostics.")));
                }
                if Instant::now() >= deadline {
                    return Err(RpcError::new("timeout","Application startup did not become available within 15 seconds; it may still start. Check status before retrying."));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Server slices stay short so a wait never monopolizes a control worker; the
/// first slice binds the runtime, so a restarted terminal ends the wait.
fn wait(
    timeout: Duration,
    mut call: impl FnMut(Command, Duration) -> Result<Response, RpcError>,
    command: Command,
) -> Result<Response, RpcError> {
    let Command::TabWait {
        id,
        until,
        output,
        lines,
        after,
        mut runtime,
        ..
    } = command
    else {
        unreachable!()
    };
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let slice = remaining
            .min(Duration::from_secs(20))
            .max(Duration::from_millis(1));
        let response = call(
            Command::TabWait {
                id,
                until: until.clone(),
                output: output.clone(),
                lines,
                after: after.clone(),
                runtime,
                timeout_ms: slice.as_millis() as u64,
            },
            slice,
        )?;
        let data = match &response.data {
            Some(data) if response.ok => data,
            _ => return Ok(response),
        };
        if !data["reached"].is_null() {
            return Ok(response);
        }
        runtime = data["runtime"].as_u64().or(runtime);
        if Instant::now() >= deadline {
            let state = data["state"].as_str().unwrap_or("no reported status");
            return Err(RpcError::new(
                "wait_timeout",
                format!(
                    "Condition not reached within {}s; current state: {state}; token: {}",
                    timeout.as_secs(),
                    data["token"].as_str().unwrap_or("unknown")
                ),
            ));
        }
    }
}

pub fn run(system: &crate::system::SystemServices) -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let json = args.iter().any(|arg| arg == "--json");
    let invocation = match parse(args) {
        Ok(value) => value,
        Err(error) => return print_error(error, json),
    };
    if let Invocation::Help(text) = invocation {
        print!("{text}");
        return 0;
    }
    match execute(system, invocation) {
        Ok(response) if response.ok => {
            println!("{}", output::success(&response, json));
            0
        }
        Ok(response) => print_error(response.error.unwrap(), json),
        Err(error) => print_error(error, json),
    }
}
fn print_error(error: RpcError, json: bool) -> i32 {
    let code = error.exit_code();
    eprintln!("{}", output::error(error, json));
    code
}

#[cfg(test)]
mod tests;
