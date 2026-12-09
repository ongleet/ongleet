//! Opening/restart writes retain lifecycle ordering and transactional recovery.
use super::*;
use crate::storage::RestartState;
use rusqlite::Connection;

fn fixture() -> (Directory, SessionRegistry, u64, u64, u64, u64) {
    let data = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    registry.create("First".into(), data.path()).unwrap();
    let session = registry.workspace.sessions[0].id;
    let first = registry.workspace.sessions[0].tabs[0].id;
    registry.create_tab(session).unwrap();
    let second = registry.workspace.sessions[0].tabs[1].id;
    registry.create_tab(session).unwrap();
    let third = registry.workspace.sessions[0].tabs[2].id;
    registry.select_tab(first).unwrap();
    registry
        .set_tab_layout(
            session,
            Some("right".into()),
            vec![second],
            Some(second),
            0.4,
        )
        .unwrap();
    registry
        .replace_plugin_data(
            session,
            Some(third),
            "draft",
            0,
            1,
            serde_json::json!({"preserve":true}),
        )
        .unwrap();
    registry
        .set_tab_tag(
            third,
            "owned".into(),
            Some(serde_json::from_value(serde_json::json!({"name":"Owned"})).unwrap()),
        )
        .unwrap();
    registry.create("Unrelated".into(), data.path()).unwrap();
    (data, registry, session, first, second, third)
}

fn audit(db: &Connection) {
    db.execute_batch("CREATE TABLE write_audit (operation TEXT, owner TEXT, id INTEGER);")
        .unwrap();
    for (table, key) in [
        ("projects", "id"),
        ("sessions", "id"),
        ("tab_definitions", "id"),
        ("open_tabs", "definition_id"),
        ("app_state", "singleton"),
        ("archives", "id"),
        ("archive_state", "singleton"),
    ] {
        if table != "open_tabs" {
            db.execute_batch(&format!("CREATE TRIGGER forbid_insert_{table} BEFORE INSERT ON {table} BEGIN SELECT RAISE(ABORT, 'unexpected structural write'); END;
                CREATE TRIGGER forbid_delete_{table} BEFORE DELETE ON {table} BEGIN SELECT RAISE(ABORT, 'unexpected structural write'); END;")).unwrap();
        }
        for (operation, record) in [("INSERT", "NEW"), ("UPDATE", "NEW"), ("DELETE", "OLD")] {
            db.execute_batch(&format!("CREATE TRIGGER audit_{operation}_{table} AFTER {operation} ON {table}
                BEGIN INSERT INTO write_audit VALUES ('{operation}', '{table}', {record}.{key}); END;")).unwrap();
        }
    }
}

fn writes(db: &Connection) -> Vec<(String, String, i64)> {
    db.prepare("SELECT operation,owner,id FROM write_audit ORDER BY rowid")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn opening_and_closing_update_only_the_opening_owner_and_preserve_both_panes() {
    let (data, mut registry, session, first, second, third) = fixture();
    let other = serde_json::to_value(&registry.workspace.sessions[1]).unwrap();
    let db = Connection::open(data.0.join("workspaces.sqlite3")).unwrap();
    audit(&db);
    registry.close_tab(third, false).unwrap();
    assert!(!registry.workspace.sessions[0].tabs[2].is_open);
    assert!(!registry.workspace.sessions[0].tabs[2]
        .plugin_data
        .contains_key(TAB_TAG_NAMESPACE));
    assert_eq!(
        registry.workspace.sessions[0].tabs[2].plugin_data["draft"].value,
        serde_json::json!({"preserve":true})
    );
    registry.open_tab(third).unwrap();
    registry.open_tab(third).unwrap(); // Existing openings keep their selections and restart flags.
    assert_eq!(registry.workspace.sessions[0].selected_tab_id, Some(first));
    assert_eq!(
        registry.workspace.sessions[0].layout().selected,
        Some(second)
    );
    assert_eq!(registry.workspace.sessions[0].layout().secondary, [second]);
    assert!(registry.workspace.sessions[0].tabs[2].resume_on_start);
    registry.prepare_terminal_closure(&[third], true).unwrap();
    registry.prepare_shutdown(true).unwrap(); // No changed flags: a write barrier, not a full save.
    assert_eq!(
        writes(&db),
        vec![
            ("UPDATE".into(), "app_state".into(), 1),
            ("DELETE".into(), "open_tabs".into(), third as i64),
            ("UPDATE".into(), "tab_definitions".into(), third as i64),
            ("UPDATE".into(), "sessions".into(), session as i64),
            ("INSERT".into(), "open_tabs".into(), third as i64),
            ("UPDATE".into(), "sessions".into(), session as i64),
            ("UPDATE".into(), "open_tabs".into(), third as i64),
            ("UPDATE".into(), "app_state".into(), 1),
        ]
    );
    assert_eq!(
        serde_json::to_value(&registry.workspace.sessions[1]).unwrap(),
        other
    );
    let expected = serde_json::to_value(registry.snapshot()).unwrap();
    assert_eq!(
        serde_json::to_value(
            registry
                .persistence
                .store()
                .unwrap()
                .load()
                .unwrap()
                .snapshot
        )
        .unwrap(),
        expected
    );
    assert!(registry
        .fold_project(registry.workspace.sessions[0].project_id, true)
        .is_err());
    assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), expected);
    drop(registry);
    assert_eq!(
        serde_json::to_value(SessionRegistry::open(&data.0).unwrap().snapshot()).unwrap(),
        expected
    );
}

#[test]
fn failed_open_commit_rolls_back_insert_and_split_then_close_failure_retains_stop_intent() {
    let (data, mut registry, session, first, second, third) = fixture();
    registry.close_tab(third, false).unwrap();
    let db = Connection::open(data.0.join("workspaces.sqlite3")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER fail_open AFTER INSERT ON open_tabs
        BEGIN UPDATE app_state SET selected_session_id=999999; END;",
    )
    .unwrap();
    let expected = serde_json::to_value(registry.snapshot()).unwrap();
    assert!(registry.open_tab(third).is_err());
    assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), expected);
    assert_eq!(
        serde_json::to_value(
            registry
                .persistence
                .store()
                .unwrap()
                .load()
                .unwrap()
                .snapshot
        )
        .unwrap(),
        expected
    );
    db.execute_batch("DROP TRIGGER fail_open;").unwrap();
    registry.open_tab(third).unwrap();
    registry.select_tab(third).unwrap();
    db.execute_batch(
        "CREATE TRIGGER fail_close AFTER UPDATE OF selected_tab_id ON sessions
        BEGIN UPDATE app_state SET selected_session_id=999999; END;",
    )
    .unwrap();
    assert!(registry.close_tab(third, false).is_err());
    let current = &registry.workspace.sessions[0];
    assert_eq!(current.id, session);
    assert_eq!(current.selected_tab_id, Some(third));
    assert!(current.tabs[2].is_open);
    assert!(!current.tabs[2].resume_on_start);
    assert!(current.tabs[2].plugin_data.contains_key("draft"));
    let stopped = serde_json::to_value(registry.snapshot()).unwrap();
    assert_eq!(
        serde_json::to_value(
            registry
                .persistence
                .store()
                .unwrap()
                .load()
                .unwrap()
                .snapshot
        )
        .unwrap(),
        stopped
    );
    drop(registry);
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), stopped);
    db.execute_batch("DROP TRIGGER fail_close;").unwrap();
    registry.close_tab(third, false).unwrap();
    assert_eq!(registry.workspace.sessions[0].selected_tab_id, Some(second));
    assert_eq!(
        registry.workspace.sessions[0].layout().selected,
        Some(first)
    );
    assert!(!registry.workspace.sessions[0].tabs[2].is_open);
}

#[test]
fn restart_batch_failure_rolls_back_every_flag_before_cleanup() {
    let (data, mut registry, _, first, second, _) = fixture();
    registry
        .persist_restart_flags(vec![
            RestartState {
                tab_id: first,
                resume_on_start: true,
            },
            RestartState {
                tab_id: second,
                resume_on_start: true,
            },
        ])
        .unwrap();
    let db = Connection::open(data.0.join("workspaces.sqlite3")).unwrap();
    audit(&db);
    db.execute_batch(&format!(
        "CREATE TRIGGER fail_second BEFORE UPDATE OF resume_on_start ON open_tabs
        WHEN OLD.definition_id={second} AND NEW.resume_on_start=0
        BEGIN SELECT RAISE(ABORT, 'second flag failed'); END;"
    ))
    .unwrap();
    let expected = serde_json::to_value(registry.snapshot()).unwrap();
    assert!(registry
        .prepare_terminal_closure(&[first, second], true)
        .unwrap_err()
        .contains("second flag failed"));
    assert!(writes(&db).is_empty());
    assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), expected);
    let stored = registry.persistence.store().unwrap().load().unwrap();
    assert!(stored.snapshot.sessions[0].tabs[0].resume_on_start);
    assert!(stored.snapshot.sessions[0].tabs[1].resume_on_start);
    assert_eq!(
        stored.snapshot.sessions[0].plugin_data,
        registry.workspace.sessions[0].plugin_data
    );
    db.execute_batch("DROP TRIGGER fail_second;").unwrap();
    registry
        .prepare_terminal_closure(&[first, second], true)
        .unwrap();
    assert_eq!(
        writes(&db),
        vec![
            ("UPDATE".into(), "open_tabs".into(), first as i64),
            ("UPDATE".into(), "open_tabs".into(), second as i64)
        ]
    );
}

#[test]
fn unchanged_and_empty_restart_sets_still_require_a_writable_database() {
    let (data, mut registry, _, first, second, third) = fixture();
    registry.close_tab(first, false).unwrap();
    registry.close_tab(second, false).unwrap();
    registry.close_tab(third, false).unwrap();
    let other = registry.workspace.sessions[1].tabs[0].id;
    registry.close_tab(other, false).unwrap();
    registry.persistence.store().unwrap().reject_writes();
    let expected = serde_json::to_value(registry.snapshot()).unwrap();
    assert!(registry.prepare_shutdown(false).is_err());
    assert!(registry.prepare_terminal_closure(&[], false).is_err());
    assert!(registry.open_tab(first).is_err());
    assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), expected);
    assert!(!registry.runtime.shutdown_complete);
    drop(registry);
    assert_eq!(
        serde_json::to_value(SessionRegistry::open(&data.0).unwrap().snapshot()).unwrap(),
        expected
    );
}

#[cfg(unix)]
#[test]
fn real_terminal_start_stop_exit_and_quit_touch_only_restart_flags() {
    let data = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    registry.create("Lifecycle".into(), data.path()).unwrap();
    let session = registry.workspace.sessions[0].id;
    let first = registry.workspace.sessions[0].tabs[0].id;
    let (channel, receive) = output();
    let terminal = start_test(&mut registry, first, data.path(), channel);
    assert_eq!(read_cwd(&registry, first, &receive), data.path());
    registry.create_tab(session).unwrap();
    let second = registry.workspace.sessions[0].tabs[1].id;
    registry
        .configure_tab(
            second,
            TabConfig {
                executable: Some("python3".into()),
                args: vec!["-c".into(), "raise SystemExit(0)".into()],
                ..Default::default()
            },
        )
        .unwrap();
    let db = Connection::open(data.0.join("workspaces.sqlite3")).unwrap();
    audit(&db);
    let (channel, _) = output();
    let exited = registry.start(second, 80, 24, channel).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !matches!(registry.status(exited).unwrap(), Status::Exited { .. }) {
        assert!(
            std::time::Instant::now() < deadline,
            "Fixture terminal did not exit"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    registry.close_terminal_session(terminal, true).unwrap();
    let (channel, receive) = output();
    registry.start(first, 80, 24, channel).unwrap();
    assert_eq!(read_cwd(&registry, first, &receive), data.path());
    registry.shutdown(true).unwrap();
    assert!(registry.runtime.terminals.is_empty());
    assert_eq!(
        writes(&db),
        vec![
            ("UPDATE".into(), "open_tabs".into(), second as i64),
            ("UPDATE".into(), "open_tabs".into(), second as i64),
            ("UPDATE".into(), "open_tabs".into(), first as i64),
            ("UPDATE".into(), "open_tabs".into(), first as i64),
            ("UPDATE".into(), "app_state".into(), 1),
        ]
    );
    drop(registry);
    let restored = SessionRegistry::open(&data.0).unwrap();
    assert!(restored.workspace.sessions[0].tabs[0].resume_on_start);
    assert!(!restored.workspace.sessions[0].tabs[1].resume_on_start);
    assert!(restored.runtime.terminals.is_empty());
}

#[cfg(unix)]
#[test]
fn failed_start_persistence_releases_the_new_pty_even_when_restart_was_already_enabled() {
    use crate::system::{CleanupGuarantee, Launch, TerminalControl, TerminalIo, TerminalService};
    use std::sync::{Arc, Mutex};
    struct RecordingTerminal {
        inner: Arc<dyn TerminalService>,
        control: Arc<Mutex<Option<Arc<dyn TerminalControl>>>>,
    }
    impl TerminalService for RecordingTerminal {
        fn cleanup_guarantee(&self) -> CleanupGuarantee {
            self.inner.cleanup_guarantee()
        }
        fn post_exit_drain_timeout(&self) -> Option<Duration> {
            self.inner.post_exit_drain_timeout()
        }
        fn spawn(&self, launch: Launch) -> Result<TerminalIo, String> {
            let io = self.inner.spawn(launch)?;
            *self.control.lock().unwrap() = Some(io.control.clone());
            Ok(io)
        }
    }
    for enabled in [false, true] {
        let data = Directory::new();
        let mut registry = SessionRegistry::open(&data.0).unwrap();
        registry
            .create("Failed startup commit".into(), data.path())
            .unwrap();
        let tab = registry.workspace.sessions[0].tabs[0].id;
        registry
            .configure_tab(
                tab,
                TabConfig {
                    executable: Some("python3".into()),
                    args: vec!["-c".into(), "import time; time.sleep(60)".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        registry
            .persist_restart_flags(vec![RestartState {
                tab_id: tab,
                resume_on_start: enabled,
            }])
            .unwrap();
        let control = Arc::new(Mutex::new(None));
        registry.system.terminal = Arc::new(RecordingTerminal {
            inner: registry.system.terminal.clone(),
            control: control.clone(),
        });
        registry.persistence.store().unwrap().reject_writes();
        let (channel, _) = output();
        assert!(registry.start(tab, 80, 24, channel).is_err());
        assert!(control
            .lock()
            .unwrap()
            .as_ref()
            .expect("Real PTY must have been spawned")
            .released());
        assert!(registry.runtime.terminals.is_empty());
        assert_eq!(
            registry.workspace.sessions[0].tabs[0].resume_on_start,
            enabled
        );
        assert_eq!(
            registry
                .persistence
                .store()
                .unwrap()
                .load()
                .unwrap()
                .snapshot
                .sessions[0]
                .tabs[0]
                .resume_on_start,
            enabled
        );
    }
}

#[test]
fn manual_openings_select_the_new_tab_in_the_active_split_group() {
    let (_data, mut registry, session, first, second, _) = fixture();
    registry.select(session).unwrap();
    registry.select_tab(second).unwrap();
    let opened = registry
        .create_plugin_tab_with_focus(
            session,
            "Manual".into(),
            "terminal".into(),
            1,
            serde_json::json!({"executable":"bash"}),
            true,
        )
        .unwrap();
    let session = opened
        .sessions
        .iter()
        .find(|item| item.id == session)
        .unwrap();
    let id = session.tabs.last().unwrap().id;
    assert_eq!(opened.selected_id, Some(session.id));
    assert_eq!(session.selected_tab_id, Some(id));
    assert!(session.layout().secondary.contains(&id));
    assert_eq!(session.layout().selected, Some(first));
    assert!(session.tabs.last().unwrap().notifications.is_empty());
}

#[test]
fn background_openings_preserve_selection_and_notify_only_inactive_sessions() {
    let (_data, mut registry, session, first, second, _) = fixture();
    let selected = registry.workspace.selected_id;
    let opened = registry
        .create_plugin_tab(
            session,
            "Background".into(),
            "terminal".into(),
            1,
            serde_json::json!({"executable":"bash"}),
        )
        .unwrap();
    let item = opened
        .sessions
        .iter()
        .find(|item| item.id == session)
        .unwrap();
    let tab = item.tabs.last().unwrap();
    assert_eq!(opened.selected_id, selected);
    assert_eq!(item.selected_tab_id, Some(first));
    assert_eq!(item.layout().selected, Some(second));
    assert_eq!(tab.notifications.get("ongleet.tab-opened"), Some(&1));
    let id = tab.id;
    registry.set_tab_notification_focus(id, true).unwrap();
    assert!(!registry.runtime.tab_notifications.contains_key(&id));
    registry.select(session).unwrap();
    let opened = registry
        .create_plugin_tab(
            session,
            "Active session".into(),
            "terminal".into(),
            1,
            serde_json::json!({"executable":"bash"}),
        )
        .unwrap();
    let item = opened
        .sessions
        .iter()
        .find(|item| item.id == session)
        .unwrap();
    assert_eq!(item.selected_tab_id, Some(first));
    assert!(item.tabs.last().unwrap().notifications.is_empty());
}

#[test]
fn failed_background_creation_does_not_publish_notifications() {
    let (_data, mut registry, session, _, _, _) = fixture();
    registry.persistence.store().unwrap().reject_writes();
    let expected = serde_json::to_value(registry.snapshot()).unwrap();
    assert!(registry
        .create_plugin_tab(
            session,
            "Rejected".into(),
            "terminal".into(),
            1,
            serde_json::json!({"executable":"bash"}),
        )
        .is_err());
    assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), expected);
}

#[test]
fn agent_session_creation_keeps_selection_and_project_folding_durable() {
    let (data, mut registry, _, _, _, _) = fixture();
    let config = Directory::new();
    let project = registry.workspace.projects[0].id;
    crate::actions::load_project(&config.0, project).unwrap();
    registry.fold_project(project, true).unwrap();
    let selected = registry.workspace.selected_id;
    let previous_tabs: Vec<_> = registry
        .workspace
        .sessions
        .iter()
        .map(|session| session.selected_tab_id)
        .collect();
    let opened = registry
        .create_from_first_action(
            Some(project),
            "Agent session".into(),
            data.path(),
            &config.0,
            String::new(),
            false,
        )
        .unwrap();
    assert_eq!(opened.selected_id, selected);
    assert!(opened.projects[0].collapsed);
    for (session, selected_tab) in opened.sessions.iter().zip(previous_tabs) {
        assert_eq!(session.selected_tab_id, selected_tab);
    }
    let created = opened.sessions.last().unwrap();
    assert_eq!(created.name, "Agent session");
    assert_eq!(created.selected_tab_id, Some(created.tabs[0].id));
    assert_eq!(
        created.tabs[0].notifications.get("ongleet.tab-opened"),
        Some(&1)
    );
    drop(registry);
    let restored = SessionRegistry::open(&data.0).unwrap().snapshot();
    assert_eq!(restored.selected_id, selected);
    assert!(restored.projects[0].collapsed);
    assert_eq!(restored.sessions.last().unwrap().name, "Agent session");
}
