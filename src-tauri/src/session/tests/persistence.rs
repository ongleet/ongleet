//! Observe actual SQLite writes independently of the Diesel implementation.
use super::*;
use rusqlite::Connection;

fn fixture() -> (Directory, SessionRegistry, u64, u64, u64, u64) {
    let data = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    registry.create("First".into(), data.path()).unwrap();
    let first = registry.workspace.sessions[0].id;
    let primary = registry.workspace.sessions[0].tabs[0].id;
    registry.create_tab(first).unwrap();
    let secondary = registry.workspace.sessions[0].tabs[1].id;
    registry.select_tab(primary).unwrap();
    registry
        .set_tab_layout(
            first,
            Some("right".into()),
            vec![secondary],
            Some(secondary),
            0.4,
        )
        .unwrap();
    registry
        .replace_plugin_data(
            first,
            None,
            "opaque",
            0,
            7,
            serde_json::json!({"preserve": "unrelated payload"}),
        )
        .unwrap();
    registry.create("Second".into(), data.path()).unwrap();
    let second = registry.workspace.sessions[1].id;
    // Include a real archived payload in the data that targeted writes must retain.
    registry.create("Archived".into(), data.path()).unwrap();
    let archived = registry.workspace.selected_id.unwrap();
    registry.close(archived, false).unwrap();
    registry.select(second).unwrap();
    (data, registry, first, second, primary, secondary)
}

fn install_write_audit(db: &Connection) {
    db.execute_batch("CREATE TABLE write_audit (owner TEXT, id INTEGER);")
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
        db.execute_batch(&format!(
            "CREATE TRIGGER forbid_insert_{table} BEFORE INSERT ON {table} BEGIN SELECT RAISE(ABORT, 'unexpected insert'); END;
             CREATE TRIGGER forbid_delete_{table} BEFORE DELETE ON {table} BEGIN SELECT RAISE(ABORT, 'unexpected delete'); END;
             CREATE TRIGGER audit_{table} AFTER UPDATE ON {table} BEGIN INSERT INTO write_audit VALUES ('{table}', NEW.{key}); END;"
        )).unwrap();
    }
}

#[test]
fn targeted_updates_change_only_owner_rows_and_preserve_rollback_baseline() {
    let (data, mut registry, first, second, primary, secondary) = fixture();
    let db = Connection::open(data.0.join("workspaces.sqlite3")).unwrap();
    let archive: String = db
        .query_row("SELECT payload_json FROM archives", [], |row| row.get(0))
        .unwrap();
    install_write_audit(&db);
    let project = registry.workspace.sessions[0].project_id;
    let untouched = serde_json::to_value(&registry.workspace.sessions[1]).unwrap();
    registry.select(first).unwrap();
    registry.select_tab(secondary).unwrap();
    registry.rename_tab(primary, "Renamed tab".into()).unwrap();
    registry
        .update_details(
            first,
            project,
            "Renamed session".into(),
            data.path(),
            Some("Saved description".into()),
        )
        .unwrap();
    registry
        .update_project(project, "Renamed project".into(), data.path())
        .unwrap();
    assert_eq!(
        registry.workspace.sessions[0].selected_tab_id,
        Some(secondary)
    );
    assert_eq!(
        registry.workspace.sessions[0].layout().selected,
        Some(primary)
    );
    assert_eq!(
        registry.workspace.sessions[0].layout().direction.as_deref(),
        Some("right")
    );
    assert_eq!(
        serde_json::to_value(&registry.workspace.sessions[1]).unwrap(),
        untouched
    );
    let writes: Vec<(String, u64)> = db
        .prepare("SELECT owner,id FROM write_audit ORDER BY rowid")
        .unwrap()
        .query_map([], |row| {
            Ok((row.get(0)?, u64::try_from(row.get::<_, i64>(1)?).unwrap()))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        writes,
        vec![
            ("app_state".into(), 1),
            ("sessions".into(), first),
            ("tab_definitions".into(), primary),
            ("sessions".into(), first),
            ("projects".into(), project)
        ]
    );
    assert_eq!(
        db.query_row("SELECT payload_json FROM archives", [], |row| row
            .get::<_, String>(0))
            .unwrap(),
        archive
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
    // No-op selections and renames must not even attempt a database write.
    registry.persistence.store().unwrap().reject_writes();
    registry.select(first).unwrap();
    registry.select_tab(secondary).unwrap();
    registry.rename_tab(primary, "Renamed tab".into()).unwrap();
    registry
        .update_details(first, project, "Renamed session".into(), data.path(), None)
        .unwrap();
    registry
        .update_project(project, "Renamed project".into(), data.path())
        .unwrap();
    // A later full-snapshot failure must roll back to the targeted commits.
    assert!(registry.fold_project(project, true).is_err());
    assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), expected);
    assert_eq!(registry.workspace.selected_id, Some(first));
    assert_ne!(registry.workspace.selected_id, Some(second));
    drop(registry);
    let restored = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(serde_json::to_value(restored.snapshot()).unwrap(), expected);
}

#[test]
fn targeted_write_failures_leave_memory_and_disk_unchanged() {
    let (data, mut registry, first, _, primary, secondary) = fixture();
    let project = registry.workspace.sessions[0].project_id;
    let expected = serde_json::to_value(registry.snapshot()).unwrap();
    registry.persistence.store().unwrap().reject_writes();
    assert!(registry.select(first).is_err());
    assert!(registry.select_tab(secondary).is_err());
    assert!(registry.rename_tab(primary, "Rejected".into()).is_err());
    assert!(registry
        .update_details(
            first,
            project,
            "Rejected".into(),
            data.path(),
            Some("Rejected description".into())
        )
        .is_err());
    assert!(registry
        .update_project(project, "Rejected".into(), data.path())
        .is_err());
    assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), expected);
    drop(registry);
    assert_eq!(
        serde_json::to_value(SessionRegistry::open(&data.0).unwrap().snapshot()).unwrap(),
        expected
    );
}

#[test]
fn split_selection_commit_failure_rolls_back_both_panes_and_connection_remains_usable() {
    let (data, mut registry, first, _, primary, secondary) = fixture();
    let db = Connection::open(data.0.join("workspaces.sqlite3")).unwrap();
    // The trigger permits the session row update but causes a deferred FK
    // failure at COMMIT, after the active tab and layout have both changed.
    db.execute_batch(
        "CREATE TRIGGER fail_selection AFTER UPDATE OF selected_tab_id ON sessions
        BEGIN UPDATE app_state SET selected_session_id=999999; END;",
    )
    .unwrap();
    let expected = serde_json::to_value(registry.snapshot()).unwrap();
    assert!(registry.select_tab(secondary).is_err());
    assert_eq!(
        registry.workspace.sessions[0].selected_tab_id,
        Some(primary)
    );
    assert_eq!(
        registry.workspace.sessions[0].layout().selected,
        Some(secondary)
    );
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
    db.execute_batch("DROP TRIGGER fail_selection;").unwrap();
    registry.select_tab(secondary).unwrap();
    let session = registry
        .persistence
        .store()
        .unwrap()
        .load()
        .unwrap()
        .snapshot
        .sessions
        .into_iter()
        .find(|session| session.id == first)
        .unwrap();
    assert_eq!(session.selected_tab_id, Some(secondary));
    assert_eq!(session.layout().selected, Some(primary));
}

#[test]
fn targeted_storage_reports_a_missing_row_instead_of_succeeding() {
    let (_data, mut registry, _, _, primary, _) = fixture();
    let store = registry.persistence.store_mut().unwrap();
    assert!(store
        .update(&MetadataUpdate::TabName {
            id: u64::MAX,
            name: "Invalid SQL ID".into(),
            plugin_data: Default::default(),
        })
        .is_err());
    assert!(store
        .update(&MetadataUpdate::TabName {
            id: 999999,
            name: "Missing".into(),
            plugin_data: Default::default(),
        })
        .is_err());
    store
        .update(&MetadataUpdate::TabName {
            id: primary,
            name: "Still usable".into(),
            plugin_data: Default::default(),
        })
        .unwrap();
    assert_eq!(
        store.load().unwrap().snapshot.sessions[0].tabs[0].name,
        "Still usable"
    );
}

#[test]
#[ignore = "manual SQLite benchmark; timings are observations, not assertions"]
fn targeted_metadata_benchmark() {
    const ITERATIONS: usize = 20;
    for (session_count, tabs_per_session) in [(2_u64, 3_u64), (200, 10)] {
        let (data, mut registry, _, _, _, _) = fixture();
        let mut metadata = registry.persistence.store().unwrap().load().unwrap();
        let template = metadata.snapshot.sessions[0].clone();
        metadata.snapshot.sessions = (1..=session_count)
            .map(|id| {
                let mut session = template.clone();
                session.id = id;
                session.display_order = (id - 1) as usize;
                session.tabs = (1..=tabs_per_session)
                    .map(|offset| {
                        let mut tab = template.tabs[0].clone();
                        tab.id = (id - 1) * tabs_per_session + offset;
                        tab.display_order = (offset - 1) as usize;
                        tab.plugin_data.insert(
                            "benchmark".into(),
                            Namespace {
                                version: 1,
                                revision: 1,
                                value: serde_json::json!({"text": "x".repeat(1024)}),
                            },
                        );
                        tab
                    })
                    .collect();
                session.selected_tab_id = Some(session.tabs[0].id);
                session.store_layout(Default::default());
                session.normalize_layout();
                session
            })
            .collect();
        metadata.snapshot.selected_id = Some(1);
        metadata.session_sequence = session_count;
        metadata.tab_sequence = session_count * tabs_per_session;
        metadata.archives.clear();
        registry
            .persistence
            .store_mut()
            .unwrap()
            .save(&metadata)
            .unwrap();
        drop(registry);
        let mut registry = SessionRegistry::open(&data.0).unwrap();
        for operation in [
            "select-session",
            "select-tab",
            "rename-tab",
            "configure-tab",
            "replace-tab-data",
            "replace-session-data",
        ] {
            let measure = |registry: &mut SessionRegistry, targeted: bool| {
                let started = std::time::Instant::now();
                for index in 0..ITERATIONS {
                    let id = if index % 2 == 0 { 2 } else { 1 };
                    let name = format!("benchmark-{}", index % 2);
                    if targeted {
                        match operation {
                            "select-session" => {
                                registry.select(id).unwrap();
                            }
                            "select-tab" => {
                                registry.select_tab(id).unwrap();
                            }
                            "rename-tab" => {
                                registry.rename_tab(1, name).unwrap();
                            }
                            "configure-tab" => {
                                let mut config =
                                    registry.workspace.sessions[0].tabs[0].config.clone();
                                config["args"] = serde_json::json!([name]);
                                registry.configure_plugin_tab(1, config).unwrap();
                            }
                            _ => {
                                let tab = (operation == "replace-tab-data").then_some(1);
                                let revision = registry
                                    .read_plugin_data(1, tab, "benchmark")
                                    .unwrap()
                                    .map_or(0, |data| data.revision);
                                registry.replace_plugin_data(1, tab, "benchmark", revision, 1,
                                    serde_json::json!({"text": "x".repeat(1024), "counter":index % 2})).unwrap();
                            }
                        }
                    } else {
                        match operation {
                            "select-session" => registry.workspace.selected_id = Some(id),
                            "select-tab" => {
                                registry.workspace.sessions[0].activate_layout_tab(id, false)
                            }
                            "rename-tab" => registry.workspace.sessions[0].tabs[0].name = name,
                            "configure-tab" => {
                                registry.ensure_tab_available(1).unwrap();
                                let tab = &registry.workspace.sessions[0].tabs[0];
                                let mut config = tab.config.clone();
                                config["args"] = serde_json::json!([name]);
                                crate::plugins::validate(&tab.kind, tab.config_version, &config)
                                    .unwrap();
                                registry.workspace.sessions[0].tabs[0].config = config;
                            }
                            _ => {
                                registry.ensure_session_available(1).unwrap();
                                let data = if operation == "replace-tab-data" {
                                    &mut registry.workspace.sessions[0].tabs[0].plugin_data
                                } else {
                                    &mut registry.workspace.sessions[0].plugin_data
                                };
                                let revision =
                                    data.get("benchmark").map_or(0, |data| data.revision);
                                let (_, replacement) = prepare_namespace_replacement(data, "benchmark", revision, 1,
                                    serde_json::json!({"text":"x".repeat(1024), "counter":index % 2})).unwrap();
                                *data = replacement;
                            }
                        }
                        registry.persist().unwrap();
                    }
                }
                started.elapsed().as_secs_f64() / ITERATIONS as f64
            };
            let full = measure(&mut registry, false);
            let targeted = measure(&mut registry, true);
            println!("sessions={session_count} tabs={} operation={operation} full_ms={:.3} targeted_ms={:.3} ratio={:.1}x",
                session_count * tabs_per_session, full * 1000.0, targeted * 1000.0, full / targeted);
        }
    }
}

#[test]
fn config_and_namespace_updates_touch_only_owner_rows_and_preserve_legacy_pr() {
    let (data, mut registry, first, _, primary, _) = fixture();
    let db = Connection::open(data.0.join("workspaces.sqlite3")).unwrap();
    install_write_audit(&db);
    let other = serde_json::to_value(&registry.workspace.sessions[1]).unwrap();
    let archive: String = db
        .query_row("SELECT payload_json FROM archives", [], |row| row.get(0))
        .unwrap();
    let mut config = registry.workspace.sessions[0].tabs[0].config.clone();
    config["args"] = serde_json::json!(["literal; 日本語"]);
    registry
        .configure_plugin_tab(primary, config.clone())
        .unwrap();
    registry
        .configure_plugin_tab(primary, config.clone())
        .unwrap();
    let draft = serde_json::json!({"text": "unsaved content"});
    registry
        .replace_plugin_data(first, Some(primary), "draft", 0, 3, draft.clone())
        .unwrap();
    registry
        .replace_plugin_data(
            first,
            None,
            "terminal.settings",
            0,
            1,
            serde_json::json!({"theme":"dark"}),
        )
        .unwrap();
    registry
        .associate_session_pull_request(
            first,
            Some(crate::core::pull_request_compat::Association {
                repository: "example/repo".into(),
                number: 42,
            }),
        )
        .unwrap();
    let legacy: String = db
        .query_row(
            "SELECT pull_request_json FROM sessions WHERE id=?",
            [first as i64],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&legacy).unwrap(),
        serde_json::json!({"repository":"example/repo", "number":42})
    );
    // Equal namespace values still consume a revision; configuration no-ops do not.
    let same = registry
        .replace_plugin_data(first, Some(primary), "draft", 1, 3, draft)
        .unwrap();
    assert_eq!(same.revision, 2);
    registry
        .associate_session_pull_request(first, None)
        .unwrap();
    let legacy: Option<String> = db
        .query_row(
            "SELECT pull_request_json FROM sessions WHERE id=?",
            [first as i64],
            |row| row.get(0),
        )
        .unwrap();
    assert!(legacy.is_none());
    assert!(registry.workspace.sessions[0].pull_request.is_none());
    assert_eq!(
        registry.workspace.sessions[0].plugin_data["pull-request"].revision,
        2
    );
    assert_eq!(
        registry.workspace.sessions[0].plugin_data["opaque"].value,
        serde_json::json!({"preserve":"unrelated payload"})
    );
    assert_eq!(
        serde_json::to_value(&registry.workspace.sessions[1]).unwrap(),
        other
    );
    assert_eq!(
        db.query_row("SELECT payload_json FROM archives", [], |row| row
            .get::<_, String>(0))
            .unwrap(),
        archive
    );
    let writes: Vec<(String, i64)> = db
        .prepare("SELECT owner,id FROM write_audit ORDER BY rowid")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        writes,
        vec![
            ("tab_definitions".into(), primary as i64),
            ("tab_definitions".into(), primary as i64),
            ("sessions".into(), first as i64),
            ("sessions".into(), first as i64),
            ("tab_definitions".into(), primary as i64),
            ("sessions".into(), first as i64),
        ]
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
fn failed_config_and_namespace_commits_preserve_values_and_revisions() {
    let (data, mut registry, first, _, primary, _) = fixture();
    let original = registry.workspace.sessions[0].tabs[0].config.clone();
    let mut config = original.clone();
    config["args"] = serde_json::json!(["rejected"]);
    let expected = serde_json::to_value(registry.snapshot()).unwrap();
    registry.persistence.store().unwrap().reject_writes();
    registry.configure_plugin_tab(primary, original).unwrap();
    assert!(registry.configure_plugin_tab(primary, config).is_err());
    assert!(registry
        .replace_plugin_data(
            first,
            Some(primary),
            "draft",
            0,
            1,
            serde_json::json!({"text":"rejected"})
        )
        .is_err());
    assert!(registry
        .replace_plugin_data(
            first,
            None,
            "opaque",
            1,
            7,
            serde_json::json!({"preserve":"rejected"})
        )
        .is_err());
    assert!(registry
        .associate_session_pull_request(
            first,
            Some(crate::core::pull_request_compat::Association {
                repository: "example/repo".into(),
                number: 7,
            })
        )
        .is_err());
    assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), expected);
    drop(registry);
    assert_eq!(
        serde_json::to_value(SessionRegistry::open(&data.0).unwrap().snapshot()).unwrap(),
        expected
    );
}

#[test]
fn namespace_commit_failure_rolls_back_pr_compatibility_and_remains_retryable() {
    let (data, mut registry, first, _, _, _) = fixture();
    let db = Connection::open(data.0.join("workspaces.sqlite3")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER reject_namespace AFTER UPDATE OF plugin_data_json ON sessions
        BEGIN UPDATE app_state SET selected_session_id=999999; END;",
    )
    .unwrap();
    let expected = serde_json::to_value(registry.snapshot()).unwrap();
    let value = serde_json::json!({"repository":"example/repo", "number":9});
    assert!(registry
        .replace_plugin_data(first, None, "pull-request", 0, 1, value.clone())
        .is_err());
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
    db.execute_batch("DROP TRIGGER reject_namespace;").unwrap();
    let saved = registry
        .replace_plugin_data(first, None, "pull-request", 0, 1, value)
        .unwrap();
    assert_eq!(saved.revision, 1);
    assert_eq!(
        registry
            .persistence
            .store()
            .unwrap()
            .load()
            .unwrap()
            .snapshot
            .sessions[0]
            .pull_request
            .as_ref()
            .unwrap()
            .number,
        9
    );
}

#[test]
fn concurrent_namespace_writers_cannot_overwrite_the_committed_revision() {
    let (data, registry, first, _, primary, _) = fixture();
    let shared = std::sync::Arc::new(std::sync::Mutex::new(registry));
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let workers: Vec<_> = ["first", "second"]
        .into_iter()
        .map(|text| {
            let shared = shared.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                shared.lock().unwrap().replace_plugin_data(
                    first,
                    Some(primary),
                    "draft",
                    0,
                    1,
                    serde_json::json!({"text":text}),
                )
            })
        })
        .collect();
    let outcomes: Vec<_> = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect();
    assert_eq!(outcomes.iter().filter(|result| result.is_ok()).count(), 1);
    assert!(outcomes
        .iter()
        .find_map(|result| result.as_ref().err())
        .unwrap()
        .contains("revision_conflict"));
    let committed = outcomes.into_iter().find_map(Result::ok).unwrap();
    drop(shared);
    let restored = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(
        restored
            .read_plugin_data(first, Some(primary), "draft")
            .unwrap()
            .unwrap(),
        &committed
    );
}

#[cfg(unix)]
#[test]
fn full_metadata_rollback_preserves_live_runtime_ownership() {
    let (data, mut registry, _, _, tab, _) = fixture();
    let (channel, receive) = output();
    let terminal = start_test(&mut registry, tab, data.path(), channel);
    assert_eq!(read_cwd(&registry, terminal, &receive), data.path());
    registry
        .runtime
        .sdk_attachments
        .insert(tab, "current".into());
    registry
        .set_tab_notification(tab, "unread".into(), 3)
        .unwrap();
    let job = registry.runtime.admit_process(tab).unwrap();
    let expected = serde_json::to_value(registry.snapshot()).unwrap();
    registry.persistence.store().unwrap().reject_writes();
    // Structural writes mutate durable memory before the full transaction.
    let project = registry.workspace.projects[0].id;
    assert!(registry.fold_project(project, true).is_err());
    assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), expected);
    assert_eq!(registry.runtime.sdk_attachments[&tab], "current");
    assert!(registry.runtime.admit_process(tab).is_err());
    assert!(!job.cancel.load(Ordering::Acquire));
    assert!(matches!(
        registry
            .runtime
            .terminals
            .get_mut(&tab)
            .unwrap()
            .status()
            .unwrap(),
        Status::Running
    ));
    // The durable projection never includes notification/terminal presentation.
    let stored = registry.persistence.store().unwrap().load().unwrap();
    let stored_tab = stored
        .snapshot
        .sessions
        .iter()
        .flat_map(|session| &session.tabs)
        .find(|item| item.id == tab)
        .unwrap();
    assert!(!stored_tab.runtime_present);
    assert!(stored_tab.notifications.is_empty());
    job.finished.store(true, Ordering::Release);
    registry.cancel_plugin_jobs(&[tab]).unwrap();
    registry.terminate_session(terminal, true).unwrap();
}

#[test]
fn manual_title_survives_reload_and_preserves_tab_namespaces() {
    let (_data, mut registry, first, _, primary, _) = fixture();
    registry
        .replace_plugin_data(
            first,
            Some(primary),
            "opaque",
            0,
            7,
            serde_json::json!({"preserve": "tab payload"}),
        )
        .unwrap();
    let before = registry
        .workspace
        .sessions
        .iter()
        .flat_map(|session| &session.tabs)
        .find(|tab| tab.id == primary)
        .unwrap()
        .plugin_data
        .clone();
    registry.rename_tab(primary, "  Reviewer  ".into()).unwrap();
    let store = registry.persistence.store_mut().unwrap();
    let saved = store.load().unwrap();
    let tab = saved
        .snapshot
        .sessions
        .iter()
        .flat_map(|session| &session.tabs)
        .find(|tab| tab.id == primary)
        .unwrap();
    assert_eq!(tab.name, "Reviewer");
    assert_eq!(
        tab.plugin_data["ongleet.title"].value,
        serde_json::json!(true)
    );
    for (key, value) in before {
        assert_eq!(tab.plugin_data[&key], value);
    }
}
