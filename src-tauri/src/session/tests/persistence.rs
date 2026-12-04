//! Observe actual SQLite writes independently of the Diesel implementation.
use super::*;
use rusqlite::Connection;

fn fixture() -> (Directory, SessionRegistry, u64, u64, u64, u64) {
    let data = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    registry.create("First".into(), data.path()).unwrap();
    let first = registry.sessions[0].id;
    let primary = registry.sessions[0].tabs[0].id;
    registry.create_tab(first).unwrap();
    let secondary = registry.sessions[0].tabs[1].id;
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
    let second = registry.sessions[1].id;
    // Include a real archived payload in the data that targeted writes must retain.
    registry.create("Archived".into(), data.path()).unwrap();
    let archived = registry.selected_id.unwrap();
    registry.close(archived, false).unwrap();
    registry.select(second).unwrap();
    (data, registry, first, second, primary, secondary)
}

#[test]
fn targeted_updates_change_only_owner_rows_and_preserve_rollback_baseline() {
    let (data, mut registry, first, second, primary, secondary) = fixture();
    let db = Connection::open(data.0.join("workspaces.sqlite3")).unwrap();
    let archive: String = db
        .query_row("SELECT payload_json FROM archives", [], |row| row.get(0))
        .unwrap();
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
    let project = registry.sessions[0].project_id;
    let untouched = serde_json::to_value(&registry.sessions[1]).unwrap();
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
    assert_eq!(registry.sessions[0].selected_tab_id, Some(secondary));
    assert_eq!(registry.sessions[0].layout().selected, Some(primary));
    assert_eq!(
        registry.sessions[0].layout().direction.as_deref(),
        Some("right")
    );
    assert_eq!(
        serde_json::to_value(&registry.sessions[1]).unwrap(),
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
        serde_json::to_value(registry.store.as_ref().unwrap().load().unwrap().snapshot).unwrap(),
        expected
    );
    // No-op selections and renames must not even attempt a database write.
    registry.store.as_ref().unwrap().reject_writes();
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
    assert_eq!(registry.selected_id, Some(first));
    assert_ne!(registry.selected_id, Some(second));
    drop(registry);
    let restored = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(serde_json::to_value(restored.snapshot()).unwrap(), expected);
}

#[test]
fn targeted_write_failures_leave_memory_and_disk_unchanged() {
    let (data, mut registry, first, _, primary, secondary) = fixture();
    let project = registry.sessions[0].project_id;
    let expected = serde_json::to_value(registry.snapshot()).unwrap();
    registry.store.as_ref().unwrap().reject_writes();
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
    assert_eq!(registry.sessions[0].selected_tab_id, Some(primary));
    assert_eq!(registry.sessions[0].layout().selected, Some(secondary));
    assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), expected);
    assert_eq!(
        serde_json::to_value(registry.store.as_ref().unwrap().load().unwrap().snapshot).unwrap(),
        expected
    );
    db.execute_batch("DROP TRIGGER fail_selection;").unwrap();
    registry.select_tab(secondary).unwrap();
    let session = registry
        .store
        .as_ref()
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
    let store = registry.store.as_mut().unwrap();
    assert!(store
        .update(&MetadataUpdate::TabName {
            id: u64::MAX,
            name: "Invalid SQL ID".into()
        })
        .is_err());
    assert!(store
        .update(&MetadataUpdate::TabName {
            id: 999999,
            name: "Missing".into()
        })
        .is_err());
    store
        .update(&MetadataUpdate::TabName {
            id: primary,
            name: "Still usable".into(),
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
        let mut metadata = registry.store.as_ref().unwrap().load().unwrap();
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
        registry.store.as_mut().unwrap().save(&metadata).unwrap();
        drop(registry);
        let mut registry = SessionRegistry::open(&data.0).unwrap();
        for operation in ["select-session", "select-tab", "rename-tab"] {
            let measure = |registry: &mut SessionRegistry, targeted: bool| {
                let started = std::time::Instant::now();
                for index in 0..ITERATIONS {
                    let id = if index % 2 == 0 { 2 } else { 1 };
                    if targeted {
                        match operation {
                            "select-session" => registry.select(id).unwrap(),
                            "select-tab" => registry.select_tab(id).unwrap(),
                            _ => registry
                                .rename_tab(1, format!("benchmark-{}", index % 2))
                                .unwrap(),
                        };
                    } else {
                        match operation {
                            "select-session" => registry.selected_id = Some(id),
                            "select-tab" => registry.sessions[0].activate_layout_tab(id, false),
                            _ => {
                                registry.sessions[0].tabs[0].name =
                                    format!("benchmark-{}", index % 2)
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
