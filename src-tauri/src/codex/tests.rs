use super::*;
fn record(
    _system: &crate::system::SystemServices,
    path: &Path,
    launch: &str,
    input: impl Read,
) -> Result<(), String> {
    super::record_with(&crate::system::services(), path, launch, input, |_| {})
}

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!(
            "ong-codex-{}",
            nonce(&crate::system::services(),).unwrap()
        ));
        fs::create_dir(&directory).unwrap();
        Self(directory)
    }
    fn path(&self) -> PathBuf {
        self.0.join("tab.json")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn event(id: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({"hook_event_name": "SessionStart", "session_id": id}))
        .unwrap()
}

#[test]
fn records_changed_conversations_and_resumes_only_the_matching_tab() {
    let fixture = Fixture::new();
    let path = fixture.path();
    let first = begin(&crate::system::services(), &path, false).unwrap();
    assert!(first.conversation.is_none());
    record(
        &crate::system::services(),
        &path,
        &first.launch,
        event("conversation-a").as_slice(),
    )
    .unwrap();
    record(
        &crate::system::services(),
        &path,
        &first.launch,
        event("conversation-b").as_slice(),
    )
    .unwrap();
    record(
        &crate::system::services(),
        &path,
        &first.launch,
        br#"{"session_id":"conversation-b","hook_event_name":"UserPromptSubmit"}"#.as_slice(),
    )
    .unwrap();
    let next = begin(&crate::system::services(), &path, false).unwrap();
    assert_eq!(next.conversation.as_deref(), Some("conversation-b"));
    let args = codex_args(
        &next,
        &crate::system::services()
            .paths
            .hook_command("/app path/it's executable", &[RECORD_FLAG])
            .unwrap(),
        &["--model".into(), "example".into()],
    );
    assert!(args
        .windows(2)
        .any(|pair| pair == ["resume", "conversation-b"]));
    assert_eq!(&args[args.len() - 2..], ["--model", "example"]);
    assert!(begin(
        &crate::system::services(),
        &fixture.0.join("other-tab.json"),
        false
    )
    .unwrap()
    .conversation
    .is_none());
    assert!(begin(&crate::system::services(), &path, true)
        .unwrap()
        .conversation
        .is_none());
}

#[test]
fn stale_or_invalid_hooks_cannot_replace_the_saved_conversation() {
    let fixture = Fixture::new();
    let path = fixture.path();
    let old = begin(&crate::system::services(), &path, false).unwrap();
    let current = begin(&crate::system::services(), &path, false).unwrap();
    record(
        &crate::system::services(),
        &path,
        &current.launch,
        event("current").as_slice(),
    )
    .unwrap();
    record(
        &crate::system::services(),
        &path,
        &old.launch,
        event("stale").as_slice(),
    )
    .unwrap();
    assert!(record(
        &crate::system::services(),
        &path,
        &current.launch,
        event("../bad").as_slice()
    )
    .is_err());
    assert!(record(
        &crate::system::services(),
        &path,
        &current.launch,
        br#"{"session_id":"bad","hook_event_name":"SubagentStart"}"#.as_slice()
    )
    .is_err());
    assert!(record(
        &crate::system::services(),
        &path,
        &current.launch,
        vec![b'x'; LIMIT as usize + 1].as_slice()
    )
    .is_err());
    assert_eq!(
        read_state(&path).unwrap().conversation.as_deref(),
        Some("current")
    );
}

#[test]
fn large_tool_data_is_skipped_while_activity_metadata_is_recorded() {
    let fixture = Fixture::new();
    let path = fixture.path();
    let state = begin(&crate::system::services(), &path, false).unwrap();
    record(
        &crate::system::services(),
        &path,
        &state.launch,
        br#"{"session_id":"conversation","hook_event_name":"UserPromptSubmit","turn_id":"turn"}"#
            .as_slice(),
    )
    .unwrap();
    let payload = serde_json::to_vec(&serde_json::json!({
        "tool_input": {"content": "private-input".repeat(100_000)},
        "tool_response": {"output": "private-output".repeat(100_000)},
        "session_id": "conversation",
        "hook_event_name": "PermissionRequest",
        "turn_id": "turn",
        "tool_name": "Bash",
        "tool_use_id": "approval"
    }))
    .unwrap();
    record(
        &crate::system::services(),
        &path,
        &state.launch,
        payload.as_slice(),
    )
    .unwrap();
    let saved = read_state(&path).unwrap();
    assert_eq!(saved.activity, Activity::Approval);
    assert!(saved.pending_approvals.contains("approval"));
    let mapping = fs::read(&path).unwrap();
    assert!(mapping.len() < 1024);
    assert!(!String::from_utf8(mapping.clone())
        .unwrap()
        .contains("private-"));
    let mut malformed = payload;
    malformed.extend_from_slice(b" trailing garbage");
    assert!(record(
        &crate::system::services(),
        &path,
        &state.launch,
        malformed.as_slice()
    )
    .is_err());
    assert_eq!(fs::read(&path).unwrap(), mapping);
}

#[test]
fn malformed_state_fails_without_resetting_the_file() {
    let fixture = Fixture::new();
    let path = fixture.path();
    fs::write(&path, b"broken").unwrap();
    assert!(begin(&crate::system::services(), &path, false).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"broken");
}

fn hook(name: &str, turn: &str, tool: &str, call: &str) -> HookEvent {
    serde_json::from_value(serde_json::json!({
        "session_id": "conversation", "hook_event_name": name,
        "turn_id": turn, "tool_name": tool, "tool_use_id": call,
    }))
    .unwrap()
}

#[test]
fn activity_tracks_questions_approvals_and_ignores_unrelated_completions() {
    let mut state = State::default();
    apply_event(&mut state, &hook("UserPromptSubmit", "turn-1", "", "")).unwrap();
    assert_eq!(state.activity, Activity::Working);
    apply_event(
        &mut state,
        &hook("PreToolUse", "turn-1", "request_user_input", "question"),
    )
    .unwrap();
    assert_eq!(state.activity, Activity::Question);
    apply_event(
        &mut state,
        &hook("PermissionRequest", "turn-1", "Bash", "approval"),
    )
    .unwrap();
    apply_event(
        &mut state,
        &hook("PostToolUse", "turn-1", "Bash", "unrelated"),
    )
    .unwrap();
    assert_eq!(state.activity, Activity::Question);
    apply_event(
        &mut state,
        &hook("PostToolUse", "turn-1", "request_user_input", "question"),
    )
    .unwrap();
    assert_eq!(state.activity, Activity::Approval);
    apply_event(
        &mut state,
        &hook("PostToolUse", "turn-1", "Bash", "approval"),
    )
    .unwrap();
    assert_eq!(state.activity, Activity::Working);
    apply_event(&mut state, &hook("Stop", "turn-1", "", "")).unwrap();
    assert_eq!(state.activity, Activity::Idle);
    assert!(!apply_event(&mut state, &hook("PostToolUse", "turn-1", "Bash", "late")).unwrap());
    assert_eq!(state.activity, Activity::Idle);
    apply_event(&mut state, &hook("UserPromptSubmit", "turn-2", "", "")).unwrap();
    assert!(!apply_event(&mut state, &hook("Stop", "turn-1", "", "")).unwrap());
    assert_eq!(state.activity, Activity::Working);
    apply_event(&mut state, &hook("Interrupt", "turn-2", "", "")).unwrap();
    assert_eq!(state.activity, Activity::Idle);
    apply_event(&mut state, &hook("SessionEnd", "turn-2", "", "")).unwrap();
    assert_eq!(state.activity, Activity::Stopped);
}

#[test]
fn permission_hooks_without_call_ids_track_waits_until_the_tool_completes() {
    let fixture = Fixture::new();
    let path = fixture.path();
    let launch = begin(&crate::system::services(), &path, false).unwrap();
    let send = |value: serde_json::Value| {
        record(
            &crate::system::services(),
            &path,
            &launch.launch,
            serde_json::to_vec(&value).unwrap().as_slice(),
        )
        .unwrap();
    };
    send(
        serde_json::json!({"session_id":"conversation", "hook_event_name":"UserPromptSubmit", "turn_id":"turn"}),
    );
    // Real PermissionRequest metadata deliberately omits tool_use_id.
    send(
        serde_json::json!({"session_id":"conversation", "hook_event_name":"PermissionRequest", "turn_id":"turn", "tool_name":"Bash", "tool_input":{"command":"true"}}),
    );
    assert_eq!(read_state(&path).unwrap().activity, Activity::Approval);
    send(
        serde_json::json!({"session_id":"conversation", "hook_event_name":"PostToolUse", "turn_id":"turn", "tool_name":"apply_patch", "tool_use_id":"other-call"}),
    );
    assert_eq!(read_state(&path).unwrap().activity, Activity::Approval);
    send(
        serde_json::json!({"session_id":"conversation", "hook_event_name":"PostToolUse", "turn_id":"turn", "tool_name":"Bash", "tool_use_id":"approved-call"}),
    );
    let saved = read_state(&path).unwrap();
    assert_eq!(saved.activity, Activity::Working);
    assert!(saved.pending_approvals.is_empty());
    assert_eq!(saved.conversation.as_deref(), Some("conversation"));
}

#[test]
fn activity_reports_only_current_main_agent_and_keeps_mappings_separate() {
    let fixture = Fixture::new();
    let path = fixture.path();
    let old = begin(&crate::system::services(), &path, false).unwrap();
    let launch = begin(&crate::system::services(), &path, false).unwrap();
    let notifications = std::cell::Cell::new(0);
    let notify = |_: &str| notifications.set(notifications.get() + 1);
    let input = serde_json::to_vec(&serde_json::json!({"session_id":"conversation", "hook_event_name":"UserPromptSubmit", "turn_id":"turn"})).unwrap();
    record_with(
        &crate::system::services(),
        &path,
        &old.launch,
        input.as_slice(),
        notify,
    )
    .unwrap();
    assert_eq!(notifications.get(), 0);
    let subagent = br#"{"session_id":"conversation","hook_event_name":"UserPromptSubmit","agent_id":"child","turn_id":"turn"}"#;
    record_with(
        &crate::system::services(),
        &path,
        &launch.launch,
        subagent.as_slice(),
        notify,
    )
    .unwrap();
    assert_eq!(notifications.get(), 0);
    record_with(
        &crate::system::services(),
        &path,
        &launch.launch,
        input.as_slice(),
        notify,
    )
    .unwrap();
    assert_eq!(notifications.get(), 1);
    assert_eq!(read_state(&path).unwrap().activity, Activity::Working);
    let other = fixture.0.join("codex-sessions/1");
    fs::create_dir_all(&other).unwrap();
    fs::copy(&path, other.join("2.json")).unwrap();
    assert_eq!(
        activity_for_launch(&fixture.0, 1, 2, &launch.launch).unwrap(),
        Some(Activity::Working)
    );
    assert_eq!(
        activity_for_launch(&fixture.0, 1, 2, &old.launch).unwrap(),
        None
    );
    assert_eq!(
        activity_for_launch(&fixture.0, 1, 3, &launch.launch).unwrap(),
        None
    );
}

#[test]
fn activity_hook_configuration_is_scoped_and_bounded() {
    let hook = crate::system::services()
        .paths
        .hook_command("/app/ong-codex", &[RECORD_FLAG])
        .unwrap();
    let args = codex_args(&State::default(), &hook, &[]);
    for name in [
        "SessionStart",
        "UserPromptSubmit",
        "PreToolUse",
        "PostToolUse",
        "PermissionRequest",
        "Stop",
        "Interrupt",
        "SessionEnd",
    ] {
        assert!(args
            .iter()
            .any(|arg| arg.starts_with(&format!("hooks.{name}="))));
    }
    let pre = args
        .iter()
        .find(|arg| arg.starts_with("hooks.PreToolUse="))
        .unwrap();
    assert!(pre.contains("matcher=\"^request_user_input$\""));
    assert!(args
        .iter()
        .filter(|arg| arg.starts_with("hooks.Interrupt=") || arg.starts_with("hooks.SessionEnd="))
        .all(|arg| arg.contains("timeout=3")));
}

#[test]
fn hook_notifications_release_mapping_lock_before_waiting_for_gui() {
    let fixture = Fixture::new();
    let path = fixture.path();
    let state = begin(&crate::system::services(), &path, false).unwrap();
    let prompt =
        br#"{"session_id":"conversation","hook_event_name":"UserPromptSubmit","turn_id":"turn"}"#;
    record_with(&crate::system::services(), &path, &state.launch, prompt.as_slice(), |_| {
        let path = path.clone();
        let launch = state.launch.clone();
        std::thread::spawn(move || {
            record_with(&crate::system::services(), &path, &launch, br#"{"session_id":"conversation","hook_event_name":"PreToolUse","turn_id":"turn","tool_name":"request_user_input","tool_use_id":"question"}"#.as_slice(), |_| {})
        }).join().unwrap().unwrap();
    }).unwrap();
    assert_eq!(read_state(&path).unwrap().activity, Activity::Question);
}

#[test]
fn completed_responses_ignore_interrupts_duplicate_stops_and_stale_turns() {
    let fixture = Fixture::new();
    let path = fixture.path();
    let launch = begin(&crate::system::services(), &path, false).unwrap();
    let send = |name: &str, turn: &str| {
        let bytes = serde_json::to_vec(&serde_json::json!({"session_id":"conversation", "hook_event_name":name, "turn_id":turn})).unwrap();
        record(
            &crate::system::services(),
            &path,
            &launch.launch,
            bytes.as_slice(),
        )
        .unwrap();
    };
    send("UserPromptSubmit", "one");
    send("Interrupt", "one");
    send("Stop", "one");
    assert_eq!(read_state(&path).unwrap().completed_turns, 0);
    send("UserPromptSubmit", "two");
    send("Stop", "one");
    assert_eq!(read_state(&path).unwrap().completed_turns, 0);
    send("Stop", "two");
    send("Stop", "two");
    assert_eq!(read_state(&path).unwrap().completed_turns, 1);
    send("UserPromptSubmit", "three");
    send("Stop", "three");
    assert_eq!(read_state(&path).unwrap().completed_turns, 2);
}

#[test]
fn side_conversation_hooks_preserve_primary_activity_resume_and_notifications() {
    let fixture = Fixture::new();
    let path = fixture.path();
    let launch = begin(&crate::system::services(), &path, false).unwrap();
    let notifications = std::cell::Cell::new(0);
    let send = |session: &str, name: &str, turn: Option<&str>, source: Option<&str>| {
        let input = serde_json::to_vec(&serde_json::json!({
            "session_id": session, "hook_event_name": name, "turn_id": turn,
            "source": source, "tool_name": "request_user_input", "tool_use_id": "question"
        }))
        .unwrap();
        record_with(
            &crate::system::services(),
            &path,
            &launch.launch,
            input.as_slice(),
            |_| notifications.set(notifications.get() + 1),
        )
        .unwrap();
    };
    send("main", "SessionStart", None, Some("startup"));
    send("main", "UserPromptSubmit", Some("main-turn"), None);
    send("main", "PreToolUse", Some("main-turn"), None);
    let waiting = fs::read(&path).unwrap();
    let count = notifications.get();
    for name in [
        "SessionStart",
        "UserPromptSubmit",
        "PreToolUse",
        "PermissionRequest",
        "PostToolUse",
        "Stop",
        "Interrupt",
        "SessionEnd",
    ] {
        // Include missing turn IDs: SessionEnd has none in the real schema.
        for turn in [None, Some("side-turn"), Some("main-turn")] {
            send("side", name, turn, Some("fork"));
            assert_eq!(fs::read(&path).unwrap(), waiting, "side {name}");
        }
    }
    assert_eq!(notifications.get(), count);
    send("side", "SessionStart", None, Some("compact"));
    assert_eq!(fs::read(&path).unwrap(), waiting);
    assert_eq!(read_state(&path).unwrap().activity, Activity::Question);
    send("main", "SessionStart", None, Some("compact"));
    assert_eq!(read_state(&path).unwrap().activity, Activity::Question);
    send("main", "PostToolUse", Some("main-turn"), None);
    assert_eq!(read_state(&path).unwrap().activity, Activity::Working);
    send("main", "Stop", Some("main-turn"), None);
    send("side", "SessionEnd", None, None);
    let saved = read_state(&path).unwrap();
    assert_eq!(saved.activity, Activity::Idle);
    assert_eq!(saved.completed_turns, 1);
    assert_eq!(
        begin(&crate::system::services(), &path, false)
            .unwrap()
            .conversation
            .as_deref(),
        Some("main")
    );
}

#[test]
fn explicit_conversation_switch_resets_waits_and_accepts_reused_turn_ids() {
    let mut state = State::default();
    apply_event(&mut state, &hook("UserPromptSubmit", "turn", "", "")).unwrap();
    apply_event(
        &mut state,
        &hook("PreToolUse", "turn", "request_user_input", "question"),
    )
    .unwrap();
    let mut start = hook("SessionStart", "", "", "");
    start.session_id = "new-conversation".into();
    start.turn_id = None;
    start.source = Some("clear".into());
    apply_event(&mut state, &start).unwrap();
    assert_eq!(state.activity, Activity::Idle);
    assert!(!apply_event(&mut state, &hook("SessionEnd", "turn", "", "")).unwrap());
    let mut prompt = hook("UserPromptSubmit", "turn", "", "");
    prompt.session_id = start.session_id.clone();
    apply_event(&mut state, &prompt).unwrap();
    assert_eq!(state.activity, Activity::Working);
    prompt.hook_event_name = "Stop".into();
    apply_event(&mut state, &prompt).unwrap();
    assert_eq!(state.completed_turns, 1);
}

#[test]
fn input_readiness_is_launch_scoped_and_cannot_clear_active_work() {
    let fixture = Fixture::new();
    let directory = fixture.0.join("codex-sessions/1");
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join("2.json");
    let system = crate::system::services();
    let old = begin(&system, &path, false).unwrap();
    let current = begin(&system, &path, false).unwrap();
    assert_eq!(read_state(&path).unwrap().activity, Activity::Starting);
    mark_input_ready(&system, &fixture.0, 1, 2, &old.launch).unwrap();
    assert_eq!(read_state(&path).unwrap().activity, Activity::Starting);
    mark_input_ready(&system, &fixture.0, 1, 2, &current.launch).unwrap();
    assert_eq!(read_state(&path).unwrap().activity, Activity::Idle);
    record(
        &system,
        &path,
        &current.launch,
        br#"{"session_id":"main","hook_event_name":"UserPromptSubmit","turn_id":"turn"}"#
            .as_slice(),
    )
    .unwrap();
    mark_input_ready(&system, &fixture.0, 1, 2, &current.launch).unwrap();
    assert_eq!(read_state(&path).unwrap().activity, Activity::Working);
    assert_eq!(read_state(&path).unwrap().completed_turns, 0);
}
