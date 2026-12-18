use super::*;
use crate::session::SessionRegistry;
use std::path::PathBuf;
struct Fixture(PathBuf);
impl Fixture {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("ongleet-archive-{name}-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn open(&self) -> SessionRegistry {
        SessionRegistry::open(&self.0).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn note_text_survives_session_archive_and_restart_until_purged() {
    let fixture = Fixture::new("note");
    let mut registry = fixture.open();
    registry
        .create("Notes".into(), fixture.0.to_string_lossy().into_owned())
        .unwrap();
    let session = registry.workspace.sessions[0].id;
    registry
        .create_plugin_tab(
            session,
            "Note".into(),
            "note".into(),
            1,
            serde_json::json!({}),
        )
        .unwrap();
    let tab = registry.workspace.next_tab_id;
    registry
        .replace_plugin_data(
            session,
            Some(tab),
            "note",
            0,
            1,
            serde_json::json!({"text":"# Memory\n- [ ] Continue tomorrow"}),
        )
        .unwrap();
    let project = registry.workspace.sessions[0].project_id;
    registry
        .update_details(
            session,
            project,
            "Notes".into(),
            fixture.0.to_string_lossy().into_owned(),
            Some("Continue the investigation".into()),
        )
        .unwrap();
    registry.close(session, false).unwrap();
    let archive = registry.workspace.archives.last().unwrap().id;
    drop(registry);
    let mut registry = fixture.open();
    registry.restore_archive(archive).unwrap();
    assert_eq!(
        registry.workspace.sessions[0].description,
        "Continue the investigation"
    );
    let restored = registry.workspace.sessions[0]
        .tabs
        .iter()
        .find(|t| t.id == tab)
        .unwrap();
    assert_eq!(
        restored.plugin_data["note"].value["text"],
        "# Memory\n- [ ] Continue tomorrow"
    );
    assert_eq!(restored.plugin_data["note"].revision, 1);
    registry.close(session, false).unwrap();
    let archive = registry.workspace.archives.last().unwrap().id;
    registry.purge_archive(archive, true).unwrap();
    drop(registry);
    let registry = fixture.open();
    assert!(registry.workspace.sessions.is_empty());
    assert!(registry.workspace.archives.is_empty());
}

#[test]
fn archiving_restoring_and_purging_preserves_files_and_plugin_state_across_restarts() {
    let fixture = Fixture::new("restore");
    let work = fixture.0.join("work");
    std::fs::create_dir(&work).unwrap();
    let file = work.join("unchanged.txt");
    std::fs::write(&file, "keep my file").unwrap();
    let mut registry = fixture.open();
    registry
        .create("Saved session".into(), work.to_str().unwrap().into())
        .unwrap();
    let session = registry.workspace.sessions[0].id;
    let project = registry.workspace.sessions[0].project_id;
    registry
        .create_plugin_tab(
            session,
            "Files".into(),
            "files".into(),
            1,
            serde_json::json!({"folder":work,"editorFile":file}),
        )
        .unwrap();
    let tab = registry.workspace.next_tab_id;
    registry.delete_tab(tab, false).unwrap();
    assert!(!registry.workspace.sessions[0]
        .tabs
        .iter()
        .any(|entry| entry.id == tab));
    let tab_archive = registry.workspace.archives[0].id;
    registry.close(session, false).unwrap();
    assert!(registry.workspace.sessions.is_empty());
    let session_archive = registry.workspace.archives[1].id;
    drop(registry);
    let mut registry = fixture.open();
    assert_eq!(registry.workspace.archives.len(), 2);
    assert!(registry
        .restore_archive(tab_archive)
        .err()
        .unwrap()
        .contains("parent session"));
    registry.close_project(project).unwrap();
    registry.restore_archive(session_archive).unwrap();
    assert_eq!(registry.workspace.sessions[0].id, session);
    assert_eq!(registry.workspace.projects[0].id, project);
    registry.restore_archive(tab_archive).unwrap();
    let restored = registry.workspace.sessions[0]
        .tabs
        .iter()
        .find(|entry| entry.id == tab)
        .unwrap();
    assert_eq!(restored.config["editorFile"], file.to_str().unwrap());
    assert_eq!(restored.config["folder"], work.to_str().unwrap());
    assert!(registry.workspace.archives.is_empty());
    assert!(registry.runtime.terminals.is_empty());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep my file");
}

#[test]
fn retention_uses_archive_time_and_purges_only_matching_application_artifacts() {
    let fixture = Fixture::new("retention");
    let mut registry = fixture.open();
    registry
        .create(
            "Very old name but active".into(),
            fixture.0.to_str().unwrap().into(),
        )
        .unwrap();
    let session = registry.workspace.sessions[0].id;
    let tab = registry.workspace.sessions[0].tabs[0].id;
    let history = fixture.0.join("terminal-history").join(session.to_string());
    std::fs::create_dir_all(&history).unwrap();
    std::fs::write(history.join(format!("{tab}.txt")), "old output").unwrap();
    std::fs::write(history.join("999999.txt"), "unrelated output").unwrap();
    let claude = fixture.0.join("claude-sessions").join(session.to_string());
    std::fs::create_dir_all(&claude).unwrap();
    std::fs::write(claude.join(format!("{tab}.json")), "saved conversation").unwrap();
    std::fs::write(claude.join("999999.json"), "unrelated conversation").unwrap();
    registry.delete_tab(tab, false).unwrap();
    let archived = registry.workspace.archives[0].archived_at;
    let id = registry.workspace.archives[0].id;
    assert!(registry.purge_archive(id, false).is_err());
    assert_eq!(
        registry
            .purge_expired_archives(archived + RETENTION_SECONDS - 1)
            .unwrap(),
        0
    );
    assert!(history.join(format!("{tab}.txt")).exists());
    assert!(claude.join(format!("{tab}.json")).exists());
    assert_eq!(
        registry
            .purge_expired_archives(archived + RETENTION_SECONDS)
            .unwrap(),
        1
    );
    assert!(!history.join(format!("{tab}.txt")).exists());
    assert!(!claude.join(format!("{tab}.json")).exists());
    assert_eq!(
        std::fs::read_to_string(claude.join("999999.json")).unwrap(),
        "unrelated conversation"
    );
    assert_eq!(
        std::fs::read_to_string(history.join("999999.txt")).unwrap(),
        "unrelated output"
    );
    assert_eq!(registry.workspace.sessions[0].id, session);
    assert!(registry.workspace.archives.is_empty());
    drop(registry);
    let mut registry = fixture.open();
    assert!(registry.workspace.archives.is_empty());
    registry.close(session, false).unwrap();
    assert!(
        registry.workspace.archives[0].id > id,
        "Purged archive IDs must never be reused"
    );
}

#[cfg(unix)]
#[test]
fn archive_transaction_failure_rolls_back_active_metadata_and_cleanup_is_retryable() {
    let fixture = Fixture::new("rollback");
    let mut registry = fixture.open();
    registry
        .create("Keep".into(), fixture.0.to_str().unwrap().into())
        .unwrap();
    let id = registry.workspace.sessions[0].id;
    registry.persistence.store().unwrap().reject_writes();
    assert!(registry.close(id, false).is_err());
    assert_eq!(registry.workspace.sessions[0].id, id);
    assert!(registry.workspace.archives.is_empty());
    drop(registry);
    let mut registry = fixture.open();
    registry.close(id, false).unwrap();
    let archive = registry.workspace.archives[0].id;
    // A symlink under application data must not redirect cleanup into user files.
    let work = fixture.0.join("work");
    std::fs::create_dir(&work).unwrap();
    std::fs::write(work.join("1.txt"), "untouched").unwrap();
    std::os::unix::fs::symlink(&work, fixture.0.join("terminal-history")).unwrap();
    assert!(registry.purge_archive(archive, true).is_err());
    assert!(registry.workspace.archives[0].purging);
    assert!(registry.restore_archive(archive).is_err());
    drop(registry);
    let mut registry = fixture.open();
    assert!(registry.runtime.archive_cleanup_error.is_some());
    assert_eq!(
        std::fs::read_to_string(work.join("1.txt")).unwrap(),
        "untouched"
    );
    std::fs::remove_file(fixture.0.join("terminal-history")).unwrap();
    registry.purge_archive(archive, true).unwrap();
    assert!(registry.workspace.archives.is_empty());
}

#[test]
fn startup_and_new_archives_prune_expired_entries_without_touching_recent_or_active_items() {
    let fixture = Fixture::new("startup");
    let mut registry = fixture.open();
    registry
        .create("First".into(), fixture.0.to_str().unwrap().into())
        .unwrap();
    let first = registry.workspace.sessions[0].id;
    registry.close(first, false).unwrap();
    registry.workspace.archives[0].archived_at = now().unwrap() - RETENTION_SECONDS;
    registry.persist().unwrap();
    drop(registry);
    let mut registry = fixture.open();
    assert!(registry.workspace.archives.is_empty());
    registry
        .create("Second".into(), fixture.0.to_str().unwrap().into())
        .unwrap();
    let second = registry.workspace.sessions[0].id;
    registry.close(second, false).unwrap();
    registry.workspace.archives[0].archived_at = now().unwrap() - RETENTION_SECONDS;
    registry.persist().unwrap();
    registry
        .create("Still active".into(), fixture.0.to_str().unwrap().into())
        .unwrap();
    let active = registry.workspace.sessions[0].id;
    let tab = registry.workspace.sessions[0].tabs[0].id;
    registry.delete_tab(tab, false).unwrap();
    assert_eq!(registry.workspace.archives.len(), 1);
    assert!(matches!(
        registry.workspace.archives[0].item,
        ArchivedItem::Tab { .. }
    ));
    assert_eq!(registry.workspace.sessions[0].id, active);
}

#[test]
fn restores_legacy_codex_archive_with_new_wrapper_and_original_association() {
    let fixture = Fixture::new("branding");
    let mut registry = fixture.open();
    registry
        .create("Saved".into(), fixture.0.to_str().unwrap().into())
        .unwrap();
    let session = registry.workspace.sessions[0].id;
    registry.create_plugin_tab(session, "Codex".into(), "terminal".into(), 1,
        serde_json::json!({"executable":"dcodex","args":["--no-restart"],"env":{"CUSTOM":"keep"}})).unwrap();
    let tab = registry.workspace.next_tab_id;
    let mapping = fixture.0.join("codex-sessions").join(session.to_string());
    std::fs::create_dir_all(&mapping).unwrap();
    std::fs::write(
        mapping.join(format!("{tab}.json")),
        b"original conversation mapping",
    )
    .unwrap();
    registry.delete_tab(tab, false).unwrap();
    let archive = registry.workspace.archives[0].id;
    drop(registry);
    let db = rusqlite::Connection::open(fixture.0.join("workspaces.sqlite3")).unwrap();
    db.execute_batch("ALTER TABLE sessions DROP COLUMN description; PRAGMA user_version=7;")
        .unwrap();
    drop(db);
    let mut registry = fixture.open();
    registry.restore_archive(archive).unwrap();
    let restored = registry.workspace.sessions[0]
        .tabs
        .iter()
        .find(|t| t.id == tab)
        .unwrap();
    assert_eq!(restored.config["executable"], "ong-codex");
    assert_eq!(restored.config["args"], serde_json::json!(["--no-restart"]));
    assert_eq!(restored.config["env"]["CUSTOM"], "keep");
    assert_eq!(
        std::fs::read(mapping.join(format!("{tab}.json"))).unwrap(),
        b"original conversation mapping"
    );
    assert!(registry.runtime.terminals.is_empty());
}

#[cfg(unix)]
#[test]
fn lifecycle_scripts_block_failures_preserve_context_and_run_on_expiry() {
    let fixture = Fixture::new("lifecycle-hooks");
    let mut registry = fixture.open();
    registry
        .create(
            "Literal $(false)".into(),
            fixture.0.to_string_lossy().into_owned(),
        )
        .unwrap();
    let session = registry.workspace.sessions[0].id;
    let project = registry.workspace.sessions[0].project_id;
    let config_dir = fixture.0.join("config");
    let path = crate::actions::project_path(&config_dir, project);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let write = |archive: &str, delete: &str| {
        let yaml = format!("actions:\n- id: shell\n  name: Shell\n  kind: terminal\n  config:\n    executable: bash\nhooks:\n  beforeArchive: {}\n  beforeDelete: {}\n", serde_json::to_string(archive).unwrap(), serde_json::to_string(delete).unwrap());
        std::fs::write(&path, yaml).unwrap();
    };
    write("exit 7", "exit 8");
    registry.set_actions_directory(config_dir.clone());
    assert!(registry
        .close(session, true)
        .err()
        .unwrap()
        .contains("code 7"));
    assert!(registry.workspace.sessions.iter().any(|s| s.id == session));
    assert!(registry.workspace.archives.is_empty());
    write(
        "printf '%s\\n' \"$SESSION_NAME\" \"$ONGLEET_SESSION_EVENT\" > hook-context",
        "exit 8",
    );
    registry.close(session, true).unwrap();
    assert_eq!(
        std::fs::read_to_string(fixture.0.join("hook-context")).unwrap(),
        "Literal $(false)\nbeforeArchive\n"
    );
    let id = registry.workspace.archives[0].id;
    assert!(registry.purge_archive(id, false).is_err());
    assert!(registry
        .purge_archive(id, true)
        .err()
        .unwrap()
        .contains("code 8"));
    assert!(!registry.workspace.archives[0].purging);
    registry.restore_archive(id).unwrap();
    registry.close(session, true).unwrap();
    let timestamp = registry.workspace.archives[0].archived_at + RETENTION_SECONDS;
    assert!(registry.purge_expired_archives(timestamp).is_err());
    assert_eq!(registry.workspace.archives.len(), 1);
    registry.workspace.archives[0].archived_at = 0;
    registry.persist().unwrap();
    drop(registry);
    let mut registry = SessionRegistry::open_with(&fixture.0, crate::system::services()).unwrap();
    assert_eq!(registry.workspace.archives.len(), 1);
    registry.set_actions_directory(config_dir);
    assert_eq!(registry.workspace.archives.len(), 1);
    assert!(registry
        .runtime
        .archive_cleanup_error
        .as_ref()
        .unwrap()
        .contains("code 8"));
    write("exit 0", "printf '%s' \"$ONGLEET_SESSION_EVENT\" > deleted");
    assert_eq!(registry.purge_expired_archives(timestamp).unwrap(), 1);
    assert_eq!(
        std::fs::read_to_string(fixture.0.join("deleted")).unwrap(),
        "beforeDelete"
    );
    assert!(registry.workspace.archives.is_empty());
}
