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

#[test]
fn claude_hooks_track_readiness_questions_failures_and_notifications() {
    let fixture = Fixture::new();
    let path = fixture.path();
    let system = crate::system::services();
    let state = begin(&system, &path, false).unwrap();
    let emit = |name: &str, fields: serde_json::Value| {
        let mut event = serde_json::json!({"session_id":"claude-main", "hook_event_name":name});
        event
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        record_for(
            &system,
            &path,
            &state.launch,
            event.to_string().as_bytes(),
            Provider::Claude,
            |_| {},
        )
        .unwrap();
        read_state(&path).unwrap()
    };
    assert_eq!(
        emit("SessionStart", serde_json::json!({"source":"startup"})).activity,
        Activity::Idle
    );
    emit("UserPromptSubmit", serde_json::json!({}));
    assert_eq!(
        emit(
            "PreToolUse",
            serde_json::json!({"tool_name":"AskUserQuestion", "tool_use_id":"question"})
        )
        .activity,
        Activity::Question
    );
    let ignored = emit("Stop", serde_json::json!({"agent_id":"child"}));
    assert_eq!(ignored.activity, Activity::Question);
    assert_eq!(ignored.completed_turns, 0);
    assert_eq!(
        emit(
            "PostToolUseFailure",
            serde_json::json!({"tool_name":"AskUserQuestion", "tool_use_id":"question"})
        )
        .activity,
        Activity::Working
    );
    emit("PermissionRequest", serde_json::json!({"tool_name":"Bash"}));
    assert_eq!(
        emit(
            "PostToolUseFailure",
            serde_json::json!({"tool_name":"Bash", "tool_use_id":"bash"})
        )
        .activity,
        Activity::Working
    );
    let failed = emit("StopFailure", serde_json::json!({}));
    assert_eq!(failed.activity, Activity::Idle);
    assert_eq!(failed.completed_turns, 0);
    emit("UserPromptSubmit", serde_json::json!({}));
    emit(
        "PreToolUse",
        serde_json::json!({"tool_name":"AskUserQuestion", "tool_use_id":"abandoned"}),
    );
    // Claude events do not carry Codex turn IDs. A new prompt must clear waits.
    assert_eq!(
        emit("UserPromptSubmit", serde_json::json!({})).activity,
        Activity::Working
    );
    let idle = emit(
        "Notification",
        serde_json::json!({"notification_type":"idle_prompt"}),
    );
    assert_eq!(idle.activity, Activity::Idle);
    assert_eq!(idle.completed_turns, 0);
    emit("UserPromptSubmit", serde_json::json!({}));
    assert_eq!(emit("Stop", serde_json::json!({})).completed_turns, 1);
    assert_eq!(emit("Stop", serde_json::json!({})).completed_turns, 1);
}

#[test]
fn opencode_ignores_snapshots_from_a_previous_launch_or_after_exit() {
    let fixture = Fixture::new();
    let system = crate::system::services();
    let path = fixture.0.join("2.json");
    let old = begin(&system, &path, false).unwrap();
    let current = begin(&system, &path, false).unwrap();
    let snapshot = br#"{"session":"ses_stale","activity":"working","completed":1}"#;
    opencode::record(&system, &path, &old.launch, &snapshot[..]).unwrap();
    assert_eq!(read_state(&path).unwrap().activity, Activity::Starting);
    stopped(&system, &path, &current.launch).unwrap();
    opencode::record(&system, &path, &current.launch, &snapshot[..]).unwrap();
    let saved = read_state(&path).unwrap();
    assert_eq!(saved.activity, Activity::Stopped);
    assert_eq!(saved.conversation, None);
    assert_eq!(saved.completed_turns, 0);
}

#[test]
fn provider_readers_do_not_mix_conversations_for_the_same_tab() {
    let fixture = Fixture::new();
    let system = crate::system::services();
    for (provider, id) in [
        (Provider::Codex, "codex-id"),
        (Provider::Claude, "claude-id"),
    ] {
        let directory = fixture.0.join(provider.mapping_directory()).join("1");
        system.files.private_directory(&directory, true).unwrap();
        let path = directory.join("2.json");
        let state = begin(&system, &path, false).unwrap();
        let event = serde_json::json!({"session_id":id,"hook_event_name":"SessionStart"});
        record_for(
            &system,
            &path,
            &state.launch,
            event.to_string().as_bytes(),
            provider,
            |_| {},
        )
        .unwrap();
        let activity = activity_for_provider(&fixture.0, 1, 2, &state.launch, provider).unwrap();
        assert_eq!(activity, Some(Activity::Idle));
        let other = if provider == Provider::Codex {
            Provider::Claude
        } else {
            Provider::Codex
        };
        assert_eq!(
            activity_for_provider(&fixture.0, 1, 2, &state.launch, other).unwrap(),
            None
        );
        assert_eq!(read_state(&path).unwrap().conversation.as_deref(), Some(id));
    }
}

#[test]
fn resumed_claude_session_start_releases_startup_gate() {
    for provider in [Provider::Codex, Provider::Claude] {
        let mut state = State {
            conversation: Some("conversation".into()),
            activity: Activity::Starting,
            ..State::default()
        };
        let event = hook("SessionStart", "", "", "");
        apply_event_for(&mut state, &event, provider).unwrap();
        assert_eq!(
            state.activity,
            if provider == Provider::Claude {
                Activity::Idle
            } else {
                Activity::Starting
            }
        );
    }
}
