use super::{invalid, RpcError};

// Keep usage and effects together so every command has useful scoped help.
const COMMANDS: &[(&str, &str, &str)] = &[
    ("plugin", "install PATH [--replace]", "Copy a compiled trusted local tab package into the running instance. Close all plugin tabs before replacement; configVersion must stay unchanged."),
    ("plugin", "list", "List installed external packages and revisions."),
    ("plugin", "inspect ID", "Read an installed package manifest and resource list."),
    ("plugin", "remove ID", "Remove an external plugin after closing all its tabs. Saved definitions, configuration, data and archives are retained."),
    ("session", "layout ID --direction right|below|none --secondary JSON [--selected ID] [--ratio NUMBER]", "Set two tab groups in this session. Secondary is an array of open tab IDs. Ratio is 0.2 to 0.8; empty groups merge automatically. None joins all tabs."),
    ("tab", "capabilities ID", "Discover declared state/actions and attachment availability. Never opens or selects tabs."),
    ("tab", "state ID [--args JSON]", "Read compact plugin state with validated arguments. Hidden open tabs remain callable."),
    ("tab", "invoke ID ACTION [--args JSON]", "Invoke a declared action. Five-second timeout; an action may have executed after timeout. Never retry automatically."),
    ("room", "post ROOM_TAB_ID --text TEXT [--from TAB_ID|none]", "Post a message (at most 4096 UTF-8 bytes) to a Meeting room tab. Every subscribed agent except the sender receives it in its terminal once idle. --from defaults to ONGLEET_TAB_ID; outside a terminal, or with none, the message is from the user. Returns data.id, data.deliveredTo and data.skipped."),
    ("room", "read ROOM_TAB_ID [--after MESSAGE_ID] [--limit N]", "Read participants and messages. Without --after, returns the latest N messages (default 20, maximum 100); with --after, returns up to N newer messages, oldest first. data.lastMessageId orders the next read."),
    ("room", "join ROOM_TAB_ID [--tab TAB_ID]", "Subscribe an agent tab of the room's session; --tab defaults to ONGLEET_TAB_ID. The tab must be an open terminal configured with agentReceiver: true."),
    ("room", "leave ROOM_TAB_ID [--tab TAB_ID]", "Unsubscribe a tab; --tab defaults to ONGLEET_TAB_ID. Messages already queued for it are not withdrawn."),
    ("archive", "list", "List archived sessions/tabs with archive IDs, expiry times and pending-cleanup errors. Retention is 30 days from archival, not from last use."),
    ("archive", "restore ID", "Restore saved IDs, plugin configuration and opening state. Previously running terminals may launch fresh commands when a frontend connects. Restore an archived parent session before its separately archived tabs. Working directories/files are never created or restored."),
    ("archive", "purge ID --confirm", "Permanently delete this archive and its Ongleet terminal history/Codex mappings. Requires --confirm. Never deletes working files or Codex's own conversations."),
    ("archive", "prune --confirm", "Permanently purge archives aged at least 30 days and retry pending cleanup. Also runs automatically at startup and when archiving. Requires --confirm for explicit CLI invocation."),
    ("session", "archive ID [--confirm]", "Archive this session and its tabs for 30 days. Stop running processes with --confirm. Equivalent to session close; working files remain untouched."),
    ("tab", "archive ID [--confirm]", "Archive a tab definition for 30 days. Stop running processes with --confirm. Equivalent to tab delete; tab close only closes the opening."),
    ("tab", "types", "Discover bundled and installed plugins with short descriptions and configuration field descriptions, schemas, defaults, constraints and valid JSON examples."),
    ("tab", "actions [--session ID]", "List available tab actions for this session with action IDs, plugin kinds, versions and copied configuration. Excludes external commands and unavailable plugins."),
    ("tab", "list [--session ID]", "List all plugin tab definitions, copied configuration, openings, observed status and restart eligibility."),
    ("tab", "create [--session ID] (--action ACTION_ID | --kind PLUGIN_ID) [--name NAME] [--config JSON]", "Open a fresh plugin tab from a configured project action, or directly from a type with --kind PLUGIN_ID. Discover action IDs with tab actions --session ID, and configuration fields with tab types. --config replaces the complete action configuration before launch. External command actions cannot open tabs."),
    ("tab", "input ID --text TEXT [--enter]", "Send literal UTF-8 text to a running terminal, optionally followed by Enter (CR). Enter waits 500ms even with empty text, so it can submit a preceding text write. Codex startup/setup rejects input before writing; complete directory trust manually and retry after idle. Maximum 8 KiB including Enter. Codex prompt text uses negotiated bracketed paste; control keys and shell input remain raw. Success means PTY write, not command completion. After timeout, inspect the terminal before retrying: input may already have arrived. Returns data.token, captured before the write; pass it to tab wait --after."),
    ("tab", "keys ID KEY [KEY...]", "Send 1 to 32 named keys as raw input, one write per key 50ms apart: enter, tab, shift+tab, escape, backspace, delete, insert, home, end, pageup, pagedown, up, down, left, right, f1-f12, space, ctrl+LETTER, alt+KEY, ctrl/alt/shift+arrow, or one literal character such as y. Arrows follow the terminal's cursor key mode. Works during agent startup so escape/ctrl+c can interrupt. Unknown names reject the whole batch before writing. Needs an open terminal tab; hidden tabs work. Returns data.token captured before the first key."),
    ("tab", "wait ID [--until STATES] [--output REGEX] [--after TOKEN] [--lines N] [--timeout SECONDS]", "Block until a terminal reaches a status, prints matching output, or the timeout passes (default 600, maximum 86400 seconds). STATES is a comma list of idle, working, done, blocked, error, settled (idle/done/blocked/error) and exited. Status comes from Codex, Claude or OpenCode wrapper hooks or OSC 7501 reports; other programs only support exited and --output. With --after TOKEN (from tab input, keys or wait), a state must begin after the token and --output needs new output after it; without it the current state or screen may match at once. --output matches a regex (multi-line, 1 KiB maximum) against the last --lines screen lines (default 50, maximum 500), read at most four times per second. Exit and closure end the wait (exit code 10) unless exited is requested; a restarted tab never satisfies an older token. data.reached names the reached state or output; data.token orders the next wait. At most four waits run at once."),
    ("tab", "select ID", "Select an open tab without recreating plugin resources."),
    ("tab", "rename ID --name NAME", "Rename a tab definition."),
    ("tab", "reorder ID --position INDEX", "Move an open tab to a zero-based position."),
    ("tab", "open ID", "Reopen a saved definition. Terminal tabs launch their saved command anew."),
    ("tab", "close ID [--confirm]", "Close a plugin tab, retaining its definition. Running terminals require --confirm."),
    ("tab", "delete ID [--confirm]", "Archive a tab definition for 30 days and close its opening. Running terminals require --confirm. Restore with archive restore; expired archives and their Ongleet artifacts are purged. Working files remain untouched."),
    ("tab", "configure ID --config JSON", "Validate and replace plugin-specific configuration. Running terminals retain their original launch settings."),
    ("session", "tag-add ID --name NAME [--background COLOR] [--dot COLOR] [--priority NUMBER]", "Add or update one unique tag by case-insensitive name. Optional background and dot colors use #RRGGBB. Higher priorities appear first; default 0. Preserves other tags."),
    ("session", "tag-remove ID --name NAME", "Remove one tag by case-insensitive name. Missing tags are a successful no-op. Preserves other tags."),
    ("session", "tags ID", "List session tags in descending priority order."),
    ("session", "config ID", "Read complete saved session metadata, including project, directory, linked pull request and tab definitions. Use tab list for observed runtime status."),
    ("session", "configure ID [--name NAME] [--description TEXT] [--directory PATH] [--project ID]", "Update one or more session properties in one metadata transaction. At least one option is required. Directories must exist; running terminals and saved tab configurations stay unchanged."),
    ("session", "pull-request ID --target URL|OWNER/REPO|none [--number NUMBER]", "Associate a GitHub pull request with the session, or clear it with --target none. OWNER/REPO requires --number. Stores the association without contacting GitHub or opening a tab."),
    ("session", "list", "List sessions and open tabs, including IDs, selection and observed process status."),
    ("session", "create [--project ID] --name NAME [--directory PATH]", "Create and select a session; launch its project's first terminal action. Directory defaults to the group's root. Requires valid actions YAML and an existing directory. A starting status is not proof of a successful launch: poll session list."),
    ("session", "rename ID --name NAME", "Rename saved session metadata. Its directory and running processes stay unchanged."),
    ("session", "directory ID --directory PATH", "Set an existing base directory for future launches. Running processes keep their working directories."),
    ("session", "move ID --project ID", "Move a session to another project, preserving its directory and live terminals."),
    ("session", "reorder ID --position INDEX", "Move a session to a zero-based position within its project's session list."),
    ("session", "select ID", "Select a session in the interface, preserving live terminals. Use app show separately to reveal a hidden window."),
    ("session", "close ID [--confirm]", "Archive session and tab metadata for 30 days. Running processes require --confirm and are immediately killed, including contained descendants. The session directory is never deleted. This is not a window-hide operation."),
    ("project", "config ID", "Read project metadata and its complete actions YAML, including common env overrides. JSON output contains data.project and data.yaml. Existing malformed YAML can be read for repair."),
    ("project", "configure ID --file PATH", "Validate and atomically replace the project's complete actions YAML from a UTF-8 file (maximum 64 KiB). Includes actions and common env settings. Existing tab definitions and running processes keep their configuration; no action is executed. Use project rename/directory for project properties."),
    ("project", "list", "List projects with stable IDs, names, rootDirectory, displayOrder and collapsed state."),
    ("project", "create --name NAME --root PATH", "Create a project with an existing root directory. Does not create a session or directory."),
    ("project", "rename ID --name NAME", "Rename a project without changing its root or sessions."),
    ("project", "directory ID --directory PATH", "Set an existing root directory used by future sessions. Existing session directories stay unchanged."),
    ("project", "fold ID", "Collapse the sidebar group. Selection and processes stay unchanged."),
    ("project", "unfold ID", "Expand the sidebar group. Selection and processes stay unchanged."),
    ("project", "close ID", "Delete an empty project's metadata. Move or close its sessions first. Directories and group configuration files are not deleted."),
    ("app", "show", "Reveal and activate the running application. Fails if unavailable; does not start it."),
    ("app", "status", "Return pid, visible, projects, sessions and runningTerminals for the running application."),
    ("app", "quit [--confirm]", "Quit the application. Running sessions require --confirm and are immediately killed. Previously running tabs may launch as NEW processes on the next startup."),
    ("app", "start [--executable PATH]", "Explicitly start the GUI, or return status if already running. Defaults to ongleet-gui beside this CLI. Requires a graphical desktop session. Waits up to 15 seconds; after a timeout the app may still start. Run the GUI directly for startup diagnostics."),
];

const AUTOMATION: &str = r#"AUTOMATION CONTRACT
  Default output is readable text. Pass --json before the resource or after
  command arguments for structured output (including errors).
  With --json, normal results: one JSON object on stdout, exit 0:
    {"ok":true,"data":...}
  With --json, failures: one JSON object on stderr, nonzero exit:
    {"ok":false,"error":{"code":"not_found","message":"..."}}
  Parse error.code for decisions; error.message is diagnostic text.
  Text output is for humans; scripts should use --json. Help is plain text,
  exits 0, and does not contact the app. No interactive prompts are used.

  Inside Ongleet terminals, tab list/actions/create default --session to
  ONGLEET_SESSION_ID; session create defaults --project to ONGLEET_PROJECT_ID.
  Explicit options take precedence. Outside, supply the option or variable.
  Invalid context fails; there is no fallback to the selected GUI session.
  Context is fixed at terminal launch; existing terminals need relaunch.

  Discover tab action IDs with tab actions --session ID; tab types returns
  plugin configuration schemas, defaults and examples. tab create --config JSON
  applies a replacement configuration before launch; tab configure replaces
  saved configuration for future terminal launches. Neither is a JSON patch.

  Discover IDs with project list / session list; never infer IDs from
  names or list positions. Session list returns data.sessions and
  data.selectedId; project list returns data.projects. Session entries
  include tabs with id, name and status (state: starting/stopped/running/exited;
  exited status includes code). Create returns the created object in data.
  Use returned IDs for subsequent commands.

  Commands require the running app under the same user and XDG data directory.
  Only app start starts it. The CLI uses a private socket, never SQLite.
  Paths must exist; relative directory paths resolve from the CLI's cwd.
  Quote names and paths containing spaces. Shell expansion is the caller's job.
  --confirm authorizes termination; use it only when that action is intended.
  A timeout can happen AFTER a change commits. Inspect list/status before
  retrying, especially create: retries can create duplicates.
  tab input sends text with optional --enter; tab keys sends named keys;
  tab state reads the terminal screen. Each write returns data.token:
  tab wait ID --after TOKEN --until settled waits for work started by that
  write to finish. A token is bound to one terminal runtime.
  idle means a turn ended, not that the task succeeded: read the screen.
  Generic tab operations: ongleet tab --help.

EXIT CODES
  0 success                  2 invalid arguments/request
  3 app unavailable          4 ID not found
  5 confirmation required    6 operation failed
  7 permission denied        8 protocol/size/timeout
  9 wait timeout             10 terminal ended during a wait
"#;

pub(super) fn render(scope: &[String]) -> Result<String, RpcError> {
    if scope.is_empty() {
        return Ok(String::from(
            "ongleet [--json] <resource> <command> [options]\n\nRESOURCES\n  tab         Manage plugin tabs\n  plugin      Install trusted local tab packages\n  room        Talk with agents in a Meeting room tab\n  session     Manage sessions\n  project     Manage projects\n  app         Control the application\n  archive     Restore or purge archives\n\nHELP\n  ongleet tab --help                 List tab commands\n  ongleet tab create --help          Command usage and effects\n  ongleet automation --help          JSON, errors and exit codes\n  -h is an alias for --help.\n",
        ));
    }
    if scope == ["automation"] {
        return Ok(AUTOMATION.into());
    }
    if scope.len() > 2 {
        return Err(invalid(
            "Expected --help, RESOURCE --help or RESOURCE COMMAND --help",
        ));
    }
    let selected: Vec<_> = COMMANDS
        .iter()
        .filter(|(resource, usage, _)| {
            &scope[0] == resource
                && scope
                    .get(1)
                    .is_none_or(|s| usage.split_whitespace().next() == Some(s.as_str()))
        })
        .collect();
    if selected.is_empty() {
        return Err(invalid("Unknown help topic; use ongleet --help"));
    }
    if scope.len() == 1 {
        let mut text = format!("ongleet {} <command> [options]\n\nCOMMANDS\n", scope[0]);
        for (resource, usage, _) in selected {
            text.push_str(&format!("  ongleet {resource} {usage}\n"));
        }
        text.push_str(&format!(
            "\nDetails: ongleet {} <command> --help\nAutomation: ongleet automation --help\n",
            scope[0]
        ));
        return Ok(text);
    }
    let (resource, usage, description) = selected[0];
    let mut text = format!("ongleet {resource} {usage}\n\n{description}\n");
    match (*resource, scope[1].as_str()) {
        ("tab", "list" | "actions" | "create") => text.push_str(
            "\n--session defaults to ONGLEET_SESSION_ID; an explicit option wins.\nOutside a Ongleet terminal, supply --session ID or set that variable.\n",
        ),
        ("session", "create") => text.push_str(
            "\n--project defaults to ONGLEET_PROJECT_ID; an explicit option wins.\nDiscover project IDs: ongleet project list\n",
        ),
        ("tab", "wait") => text.push_str(
            "\nExamples:\n  token=$(ongleet --json tab input 42 --text 'Review the diff' --enter | jq -r .data.token)\n  ongleet --json tab wait 42 --after \"$token\" --until settled --timeout 900\n  ongleet tab wait 43 --output 'Tests: .* passed' --until exited\nExit codes: 9 timeout, 10 terminal exited/closed/restarted.\n",
        ),
        ("room", _) => text.push_str(
            "\nCreate a room: ongleet tab create --kind meeting-room --name NAME\nA room is a tab ID; find it with ongleet tab list.\n",
        ),
        ("tab", "configure") => text.push_str(
            "\n--config replaces the complete configuration, not a patch.\nFields and examples: ongleet tab types\nDiscover tab IDs: ongleet tab list\n",
        ),
        ("tab", "types") => text.push_str(
            "\nReturns data.types with configSchema, examples and notes per plugin,\nplus configuration limits and a suggested workflow.\nAvailable project actions: ongleet tab actions\n",
        ),
        _ => {}
    }
    if matches!(scope[1].as_str(), "create" | "rename" | "directory") {
        text.push_str(
            "\nQuote names/paths with spaces. Relative directory paths use the CLI cwd.\n",
        );
    }
    if matches!(scope[1].as_str(), "create" | "close" | "delete" | "quit") {
        text.push_str(
            "\nAfter a timeout, inspect list/status before retrying; changes may have committed.\n",
        );
    }
    text.push_str("\nResults are text; add --json for structured output. Errors use stderr and a nonzero exit code.\nAutomation details: ongleet automation --help\n");
    Ok(text)
}
