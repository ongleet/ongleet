use super::*;
use crate::application::lifecycle as cleanup;
use crate::terminal_session::{Output, Status};
use std::collections::BTreeMap;
use std::{
    fs,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};
use tauri::ipc::Channel;
use tauri::ipc::InvokeResponseBody;

struct Directory(std::path::PathBuf);
impl Directory {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let path = std::env::temp_dir().join(format!(
            "session-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(fs::canonicalize(path).unwrap())
    }
    fn path(&self) -> String {
        self.0.to_str().unwrap().into()
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

mod openings;
mod persistence;
mod projects;

#[cfg(unix)]
#[test]
fn shared_session_close_runs_hook_without_lock_and_preserves_archive_identity() {
    let data = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    registry.create("Closing".into(), data.path()).unwrap();
    let session = registry.workspace.sessions[0].id;
    let project = registry.workspace.sessions[0].project_id;
    let tab = registry.workspace.sessions[0].tabs[0].id;
    registry.create("Unrelated".into(), data.path()).unwrap();
    let other = registry.workspace.sessions[1].tabs[0].id;
    let config = data.0.join("config");
    let script = r#"python3 -c 'from pathlib import Path; import time; Path("hook-ready").touch();
while not Path("hook-release").exists(): time.sleep(0.01)'"#;
    let yaml = format!("actions:\n- id: shell\n  name: Shell\n  kind: terminal\n  config:\n    executable: bash\nhooks:\n  beforeArchive: {}\n", serde_json::to_string(script).unwrap());
    crate::actions::save_project_yaml_with(registry.system.files.as_ref(), &config, project, &yaml)
        .unwrap();
    registry.set_actions_directory(config);
    let (channel, receive) = output();
    let terminal = start_test(&mut registry, tab, data.path(), channel);
    assert_eq!(read_cwd(&registry, terminal, &receive), data.path());
    let shared = std::sync::Arc::new(std::sync::Mutex::new(registry));
    let worker_shared = shared.clone();
    let worker = std::thread::spawn(move || cleanup::close_session(&worker_shared, session, true));
    // Always release the bounded child on assertion failure as well.
    struct Release(std::path::PathBuf);
    impl Drop for Release {
        fn drop(&mut self) {
            let _ = fs::write(&self.0, "release");
        }
    }
    let release = Release(data.0.join("hook-release"));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !data.0.join("hook-ready").exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "Archive hook never started"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let other_shared = shared.clone();
    let (send, receive) = mpsc::channel();
    let other_worker = std::thread::spawn(move || {
        let archived = cleanup::close_tab(&other_shared, other, true, true);
        send.send(archived.map(|_| ())).unwrap();
    });
    receive
        .recv_timeout(Duration::from_secs(1))
        .expect("Archive hook held the registry lock")
        .unwrap();
    other_worker.join().unwrap();
    assert!(cleanup::close_session(&shared, session, true)
        .err()
        .unwrap()
        .starts_with("busy:"));
    assert!(matches!(
        shared
            .lock()
            .unwrap()
            .runtime
            .terminals
            .get_mut(&tab)
            .unwrap()
            .status()
            .unwrap(),
        Status::Running
    ));
    drop(release);
    worker.join().unwrap().unwrap();
    let mut registry = shared.lock().unwrap();
    assert!(!registry.runtime.terminals.contains_key(&tab));
    assert_eq!(registry.workspace.archives.len(), 2);
    assert_ne!(
        registry.workspace.archives[0].id,
        registry.workspace.archives[1].id
    );
    let archived = registry.workspace.archives.iter().find(|archive| matches!(&archive.item, archives::ArchivedItem::Session { session: saved, .. } if saved.id == session)).unwrap().id;
    registry.restore_archive(archived).unwrap();
    assert!(
        registry
            .workspace
            .sessions
            .iter()
            .find(|saved| saved.id == session)
            .unwrap()
            .tabs[0]
            .resume_on_start
    );
}

#[cfg(unix)]
#[test]
fn shared_shutdown_preserves_live_restart_set_and_stop_revalidates_runtime() {
    let data = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    registry
        .create("Restart after Quit".into(), data.path())
        .unwrap();
    let tab = registry.workspace.sessions[0].tabs[0].id;
    let (channel, receive) = output();
    let terminal = start_test(&mut registry, tab, data.path(), channel);
    assert_eq!(read_cwd(&registry, terminal, &receive), data.path());
    registry
        .runtime
        .sdk_attachments
        .insert(tab, "current".into());
    let shared = std::sync::Arc::new(std::sync::Mutex::new(registry));
    assert!(cleanup::stop_terminal(&shared, tab, terminal, "stale").is_err());
    assert!(cleanup::stop_terminal(&shared, tab, terminal + 1, "current").is_err());
    cleanup::stop_terminal(&shared, tab, terminal, "current").unwrap();
    {
        let mut registry = shared.lock().unwrap();
        assert!(registry.runtime.terminals.is_empty());
        assert!(registry.workspace.sessions[0].tabs[0].is_open);
        assert!(!registry.workspace.sessions[0].tabs[0].resume_on_start);
        let (channel, receive) = output();
        let replacement = start_test(&mut registry, tab, data.path(), channel);
        assert_eq!(read_cwd(&registry, tab, &receive), data.path());
        assert_ne!(replacement, terminal);
    }
    // A delayed Stop from the old runtime cannot terminate its replacement.
    assert!(cleanup::stop_terminal(&shared, tab, terminal, "current").is_err());
    assert!(cleanup::shutdown(&shared, false).is_err());
    assert!(matches!(
        shared
            .lock()
            .unwrap()
            .runtime
            .terminals
            .get_mut(&tab)
            .unwrap()
            .status()
            .unwrap(),
        Status::Running
    ));
    cleanup::shutdown(&shared, true).unwrap();
    assert!(shared.lock().unwrap().runtime.terminals.is_empty());
    drop(shared);
    let restored = SessionRegistry::open(&data.0).unwrap();
    assert!(restored.workspace.sessions[0].tabs[0].resume_on_start);
    assert!(restored.runtime.terminals.is_empty());
}

#[cfg(unix)]
#[test]
fn interrupted_close_cleanup_keeps_durable_stop_intent() {
    let data = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    registry
        .create("Interrupted close".into(), data.path())
        .unwrap();
    let tab = registry.workspace.sessions[0].tabs[0].id;
    let (channel, receive) = output();
    let terminal = start_test(&mut registry, tab, data.path(), channel);
    assert_eq!(read_cwd(&registry, terminal, &receive), data.path());
    // Hold the job completion boundary open to exercise an actual cleanup
    // timeout, without spawning a deliberately uncooperative child process.
    let job = std::sync::Arc::new(crate::plugins::Job::default());
    registry.runtime.plugin_jobs.insert(tab, job.clone());
    let shared = std::sync::Arc::new(std::sync::Mutex::new(registry));
    assert!(cleanup::close_tab(&shared, tab, true, false)
        .err()
        .unwrap()
        .contains("cleanup timed out"));
    assert!(job.cancel.load(Ordering::Acquire));
    let mut registry = std::sync::Arc::try_unwrap(shared)
        .ok()
        .unwrap()
        .into_inner()
        .unwrap();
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
    assert!(registry.workspace.sessions[0].tabs[0].is_open);
    assert!(!registry.workspace.sessions[0].tabs[0].resume_on_start);
    // Dropping the owner cleans up the PTY; loading the interrupted transition
    // must not restore its former automatic restart eligibility.
    job.finished.store(true, Ordering::Release);
    drop(registry);
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    assert!(registry.workspace.sessions[0].tabs[0].is_open);
    assert!(!registry.workspace.sessions[0].tabs[0].resume_on_start);
    registry.close_tab(tab, false).unwrap();
    assert!(!registry.workspace.sessions[0].tabs[0].is_open);
}

#[cfg(unix)]
#[test]
fn failed_close_finalization_retains_stopped_definitions_for_retry() {
    for operation in ["close-tab", "delete-tab", "close-session"] {
        let data = Directory::new();
        let mut registry = SessionRegistry::open(&data.0).unwrap();
        registry
            .create("Retry closure".into(), data.path())
            .unwrap();
        let session = registry.workspace.sessions[0].id;
        let tab = registry.workspace.sessions[0].tabs[0].id;
        let (channel, receive) = output();
        let terminal = start_test(&mut registry, tab, data.path(), channel);
        assert_eq!(read_cwd(&registry, terminal, &receive), data.path());
        let connection = rusqlite::Connection::open(data.0.join("workspaces.sqlite3")).unwrap();
        // The intent commit replaces a running opening. Reject the following
        // transaction, which tries to replace the now-stopped opening.
        connection
            .execute_batch(
                "CREATE TRIGGER reject_final_close BEFORE DELETE ON open_tabs
             WHEN OLD.resume_on_start = 0
             BEGIN SELECT RAISE(ABORT, 'injected close finalization failure'); END;",
            )
            .unwrap();
        let result = match operation {
            "close-tab" => registry.close_tab(tab, true),
            "delete-tab" => registry.delete_tab(tab, true),
            _ => registry.close(session, true),
        };
        assert!(result
            .err()
            .unwrap()
            .contains("injected close finalization failure"));
        assert!(
            !registry.runtime.terminals.contains_key(&tab),
            "{operation}"
        );
        assert!(registry.workspace.sessions[0].tabs[0].is_open);
        assert!(!registry.workspace.sessions[0].tabs[0].resume_on_start);
        assert!(registry.workspace.archives.is_empty());
        drop(registry);
        let mut registry = SessionRegistry::open(&data.0).unwrap();
        assert!(registry.workspace.sessions[0].tabs[0].is_open);
        assert!(!registry.workspace.sessions[0].tabs[0].resume_on_start);
        connection
            .execute_batch("DROP TRIGGER reject_final_close;")
            .unwrap();
        match operation {
            "close-tab" => {
                registry.close_tab(tab, false).unwrap();
                assert!(!registry.workspace.sessions[0].tabs[0].is_open);
            }
            "delete-tab" => {
                registry.delete_tab(tab, false).unwrap();
                assert!(registry.workspace.sessions[0].tabs.is_empty());
                assert_eq!(registry.workspace.archives.len(), 1);
            }
            _ => {
                registry.close(session, false).unwrap();
                assert!(registry.workspace.sessions.is_empty());
                assert_eq!(registry.workspace.archives.len(), 1);
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn failed_close_intent_preserves_live_terminals_and_restart_metadata() {
    for operation in ["stop", "close-tab", "delete-tab", "close-session"] {
        let data = Directory::new();
        let mut registry = SessionRegistry::open(&data.0).unwrap();
        registry.create("Keep running".into(), data.path()).unwrap();
        let session = registry.workspace.sessions[0].id;
        let tab = registry.workspace.sessions[0].tabs[0].id;
        let (channel, receive) = output();
        let terminal = start_test(&mut registry, tab, data.path(), channel);
        assert_eq!(read_cwd(&registry, terminal, &receive), data.path());
        registry
            .runtime
            .sdk_attachments
            .insert(tab, "keep-attachment".into());
        let denied = match operation {
            "stop" => registry.close_terminal_session(terminal, false),
            "close-tab" => registry.close_tab(tab, false).map(|_| ()),
            "delete-tab" => registry.delete_tab(tab, false).map(|_| ()),
            _ => registry.close(session, false).map(|_| ()),
        };
        assert!(denied.unwrap_err().contains("confirmation"), "{operation}");
        assert_eq!(registry.runtime.sdk_attachments[&tab], "keep-attachment");
        assert!(
            registry
                .persistence
                .store()
                .unwrap()
                .load()
                .unwrap()
                .snapshot
                .sessions[0]
                .tabs[0]
                .resume_on_start
        );
        registry.persistence.store().unwrap().reject_writes();
        let result = match operation {
            "stop" => registry.close_terminal_session(terminal, true),
            "close-tab" => registry.close_tab(tab, true).map(|_| ()),
            "delete-tab" => registry.delete_tab(tab, true).map(|_| ()),
            _ => registry.close(session, true).map(|_| ()),
        };
        assert!(result.is_err(), "{operation}");
        assert!(registry.runtime.terminals.contains_key(&tab), "{operation}");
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
        assert_eq!(registry.runtime.sdk_attachments[&tab], "keep-attachment");
        assert!(registry.workspace.sessions[0].tabs[0].is_open);
        assert!(registry.workspace.sessions[0].tabs[0].resume_on_start);
        assert!(registry.workspace.archives.is_empty());
        // Explicit fixture cleanup bypasses persistence, which remains read-only.
        registry.terminate_session(terminal, true).unwrap();
        drop(registry);
        let restored = SessionRegistry::open(&data.0).unwrap();
        assert!(restored.workspace.sessions[0].tabs[0].is_open);
        assert!(restored.workspace.sessions[0].tabs[0].resume_on_start);
    }
}

#[cfg(unix)]
#[test]
fn codex_wrapper_receives_stable_context_and_records_from_a_contained_pty() {
    use std::os::unix::fs::PermissionsExt;
    let directory = Directory::new();
    let fake = directory.0.join("codex");
    fs::write(&fake, r#"#!/usr/bin/env python3
import json, os, subprocess, sys, tomllib
args = sys.argv[1:]
config = next(tomllib.loads(args[i+1]) for i, a in enumerate(args) if a == '-c' and args[i+1].startswith('hooks.'))
command = config['hooks']['SessionStart'][0]['hooks'][0]['command']
subprocess.run(command, shell=True, input=json.dumps({'session_id': 'pty-conversation', 'hook_event_name': 'SessionStart'}), text=True, check=True)
print('CONTEXT:' + os.environ['ONGLEET_SESSION_ID'] + ':' + os.environ['ONGLEET_TAB_ID'], flush=True)
"#).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
    let mut registry = SessionRegistry::open(&directory.0).unwrap();
    registry.create("Codex".into(), directory.path()).unwrap();
    let session = registry.workspace.sessions[0].id;
    let tab = registry.workspace.sessions[0].tabs[0].id;
    registry.workspace.sessions[0].tabs[0].config = serde_json::to_value(TabConfig {
        executable: Some("ong-codex".into()),
        args: vec!["--no-restart".into()],
        env: BTreeMap::from([
            (
                "PATH".into(),
                format!("{}:{}", directory.path(), std::env::var("PATH").unwrap()),
            ),
            ("ONGLEET_TAB_ID".into(), "999".into()),
        ]),
        ..Default::default()
    })
    .unwrap();
    let (channel, receive) = output();
    let terminal_id = registry.start(tab, 80, 24, channel).unwrap();
    let mut bytes = Vec::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        if let Ok(Output::Data { seq, bytes: chunk }) =
            receive.recv_timeout(Duration::from_millis(50))
        {
            bytes.extend(chunk);
            registry.runtime.terminals[&tab].acknowledge(seq).unwrap();
        }
        if matches!(registry.status(terminal_id).unwrap(), Status::Exited { .. }) {
            break;
        }
    }
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains(&format!("CONTEXT:{session}:{tab}")), "{text}");
    let saved: serde_json::Value = serde_json::from_slice(
        &fs::read(
            directory
                .0
                .join(format!("codex-sessions/{session}/{tab}.json")),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(saved["conversation"], "pty-conversation");
    registry.shutdown(true).unwrap();
}

#[test]
fn metadata_operations_preserve_identity_order_selection_and_directories() {
    let directory = Directory::new();
    fs::write(directory.0.join("keep.txt"), b"untouched").unwrap();
    let other = Directory::new();
    let mut registry = SessionRegistry::default();
    let first = registry
        .create("First".into(), directory.path())
        .unwrap()
        .selected_id
        .unwrap();
    let second = registry
        .create("Second".into(), directory.path())
        .unwrap()
        .selected_id
        .unwrap();
    assert_ne!(first, second);
    registry.select(first).unwrap();
    let state = registry.reorder(first, 1).unwrap();
    assert_eq!(state.selected_id, Some(first));
    assert_eq!(
        state
            .sessions
            .iter()
            .map(|w| (w.id, w.display_order))
            .collect::<Vec<_>>(),
        vec![(second, 0), (first, 1)]
    );
    let state = registry
        .update(first, "Renamed".into(), other.path())
        .unwrap();
    assert_eq!(state.sessions[1].id, first);
    assert_eq!(state.sessions[1].name, "Renamed");
    assert_eq!(state.sessions[1].base_directory, other.path());
    let state = registry.close(first, false).unwrap();
    assert_eq!(state.selected_id, Some(second));
    assert_eq!(state.sessions[0].display_order, 0);
    assert!(registry.close(second, false).unwrap().selected_id.is_none());
    assert_eq!(
        fs::read(directory.0.join("keep.txt")).unwrap(),
        b"untouched"
    );
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
    assert!(other.0.is_dir());
}

#[test]
fn invalid_updates_are_atomic_and_missing_directory_does_not_prevent_rename() {
    let directory = Directory::new();
    let mut registry = SessionRegistry::default();
    assert!(registry.create(" ".into(), directory.path()).is_err());
    let id = registry
        .create("Keep".into(), directory.path())
        .unwrap()
        .selected_id
        .unwrap();
    let missing = directory.0.join("missing").to_str().unwrap().to_owned();
    assert!(registry.create("Invalid".into(), missing.clone()).is_err());
    assert!(registry
        .update(id, "Wrong".into(), missing.clone())
        .is_err());
    assert!(registry.reorder(id, 8).is_err());
    assert!(registry.select(999).is_err());
    assert_eq!(registry.snapshot().selected_id, Some(id));
    assert_eq!(registry.snapshot().sessions[0].name, "Keep");
    assert!(!std::path::Path::new(&missing).exists());
    fs::remove_dir(&directory.0).unwrap();
    let state = registry
        .update(id, "Renamed".into(), directory.path())
        .unwrap();
    assert_eq!(state.sessions[0].name, "Renamed");
    assert_eq!(state.sessions[0].base_directory, directory.path());
    assert!(!directory.0.exists());
}

fn start_test(
    registry: &mut SessionRegistry,
    tab: u64,
    directory: String,
    channel: Channel<Output>,
) -> u64 {
    registry.configure_tab(tab, TabConfig {
            executable: Some("python3".into()),
            args: vec!["-u".into(), "-c".into(), "import os,time; print(os.getcwd(),flush=True); input(); print(os.getcwd(),flush=True); time.sleep(60)".into()],
            cwd_override: Some(directory), ..Default::default()
        }).unwrap();
    registry.start(tab, 80, 24, channel).unwrap()
}

fn output() -> (Channel<Output>, mpsc::Receiver<Output>) {
    let (send, receive) = mpsc::channel();
    let channel = Channel::new(move |body| {
        if let InvokeResponseBody::Json(json) = body {
            let _ = send.send(serde_json::from_str(&json).unwrap());
        }
        Ok(())
    });
    (channel, receive)
}

fn read_cwd(registry: &SessionRegistry, session: u64, receive: &mpsc::Receiver<Output>) -> String {
    let mut collected = Vec::new();
    loop {
        let Output::Data { seq, bytes } = receive.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("Expected working directory")
        };
        collected.extend(bytes);
        registry
            .runtime
            .terminals
            .get(&session)
            .unwrap()
            .acknowledge(seq)
            .unwrap();
        if collected.ends_with(b"\n") {
            if let Some(path) = String::from_utf8_lossy(&collected)
                .lines()
                .find(|line| line.starts_with('/'))
            {
                return path.trim().to_owned();
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn session_navigation_keeps_independent_ptys_and_closure_requires_confirmation() {
    let first_directory = Directory::new();
    let second_directory = Directory::new();
    let mut registry = SessionRegistry::default();
    let first = registry
        .create("First".into(), first_directory.path())
        .unwrap()
        .selected_id
        .unwrap();
    let second = registry
        .create("Second".into(), second_directory.path())
        .unwrap()
        .selected_id
        .unwrap();
    let first_tab = registry.workspace.sessions[0].tabs[0].id;
    let second_tab = registry.workspace.sessions[1].tabs[0].id;
    let (channel, receive) = output();
    let first_session = start_test(&mut registry, first_tab, first_directory.path(), channel);
    assert_eq!(
        read_cwd(&registry, first_tab, &receive),
        first_directory.path()
    );
    let session_id = registry.runtime.terminals.get(&first_tab).unwrap().id;
    registry.select(second).unwrap();
    registry
        .update(first, "Renamed".into(), second_directory.path())
        .unwrap();
    registry
        .runtime
        .terminals
        .get(&first_tab)
        .unwrap()
        .queue_input(b"\n".to_vec())
        .unwrap()
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    assert_eq!(
        read_cwd(&registry, first_tab, &receive),
        first_directory.path(),
        "Editing session metadata changed a running process's cwd"
    );
    let (channel, _) = output();
    let second_session = start_test(&mut registry, second_tab, second_directory.path(), channel);
    assert_ne!(first_session, second_session);
    registry.select(first).unwrap();
    assert_eq!(
        registry.runtime.terminals.get(&first_tab).unwrap().id,
        session_id
    );
    assert!(matches!(
        registry
            .runtime
            .terminals
            .get_mut(&first_tab)
            .unwrap()
            .status()
            .unwrap(),
        Status::Running
    ));
    assert!(registry.close(first, false).is_err());
    assert!(registry.shutdown(false).is_err());
    assert_eq!(registry.snapshot().sessions.len(), 2);
    registry.close(first, true).unwrap();
    assert!(matches!(
        registry
            .runtime
            .terminals
            .get_mut(&second_tab)
            .unwrap()
            .status()
            .unwrap(),
        Status::Running
    ));
    assert_eq!(registry.snapshot().selected_id, Some(second));
    registry.shutdown(true).unwrap();
    assert!(registry.runtime.terminals.is_empty());
    assert!(first_directory.0.is_dir() && second_directory.0.is_dir());
}

#[test]
fn tab_order_names_selection_and_last_tab_close_are_session_local() {
    let directory = Directory::new();
    let mut registry = SessionRegistry::default();
    let first = registry
        .create("First".into(), directory.path())
        .unwrap()
        .selected_id
        .unwrap();
    let a = registry.workspace.sessions[0].tabs[0].id;
    registry.create_tab(first).unwrap();
    let b = registry.workspace.sessions[0].selected_tab_id.unwrap();
    let second = registry
        .create("Second".into(), directory.path())
        .unwrap()
        .selected_id
        .unwrap();
    let c = registry.workspace.sessions[1].selected_tab_id.unwrap();
    assert!(a != b && b != c && a != c);
    registry.rename_tab(a, "Shell".into()).unwrap();
    assert!(registry.rename_tab(a, " ".into()).is_err());
    registry.select_tab(a).unwrap();
    registry.reorder_tab(a, 1).unwrap();
    assert_eq!(
        registry.workspace.sessions[0]
            .tabs
            .iter()
            .map(|t| (t.id, t.display_order))
            .collect::<Vec<_>>(),
        vec![(b, 0), (a, 1)]
    );
    assert_eq!(registry.workspace.sessions[0].selected_tab_id, Some(a));
    assert_eq!(registry.workspace.sessions[1].selected_tab_id, Some(c));
    assert_eq!(registry.workspace.selected_id, Some(second));
    registry.select(first).unwrap();
    assert_eq!(registry.workspace.sessions[0].tabs[1].name, "Shell");
    assert!(registry.reorder_tab(a, 9).is_err());
    registry.close_tab(a, false).unwrap();
    assert_eq!(registry.workspace.sessions[0].selected_tab_id, Some(b));
    registry.close_tab(b, false).unwrap();
    assert!(registry.workspace.sessions[0]
        .tabs
        .iter()
        .all(|tab| !tab.is_open));
    assert_eq!(
        registry.workspace.sessions[0].tabs.len(),
        2,
        "Closing tabs must retain their definitions"
    );
    assert_eq!(registry.workspace.sessions[0].selected_tab_id, None);
    assert_eq!(registry.workspace.sessions[1].tabs[0].id, c);
    registry.create_tab(first).unwrap();
    assert!(registry.workspace.sessions[0].selected_tab_id.unwrap() > c);
}

#[cfg(unix)]
#[test]
fn sibling_ptys_survive_tab_changes_and_session_close_preflights_all_sessions() {
    let directory = Directory::new();
    let mut registry = SessionRegistry::default();
    let session = registry
        .create("Session".into(), directory.path())
        .unwrap()
        .selected_id
        .unwrap();
    let a = registry.workspace.sessions[0].tabs[0].id;
    registry.create_tab(session).unwrap();
    let b = registry.workspace.sessions[0].selected_tab_id.unwrap();
    let (channel, receive_a) = output();
    let session_a = start_test(&mut registry, a, directory.path(), channel);
    assert_eq!(read_cwd(&registry, a, &receive_a), directory.path());
    let (channel, receive_b) = output();
    let session_b = start_test(&mut registry, b, directory.path(), channel);
    assert_eq!(read_cwd(&registry, b, &receive_b), directory.path());
    assert_ne!(session_a, session_b);
    registry.rename_tab(a, "Live shell".into()).unwrap();
    registry.reorder_tab(a, 1).unwrap();
    registry.select_tab(a).unwrap();
    let (channel, _) = output();
    assert!(registry.start(a, 80, 24, channel).is_err());
    assert!(registry.close(session, false).is_err());
    assert!(registry.close_tab(a, false).is_err());
    assert!(registry.delete_tab(a, false).is_err());
    for (tab, session) in [(a, session_a), (b, session_b)] {
        assert_eq!(registry.runtime.terminals[&tab].id, session);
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
    }
    registry.delete_tab(a, true).unwrap();
    assert!(registry.workspace.sessions[0]
        .tabs
        .iter()
        .all(|tab| tab.id != a));
    assert!(!registry.runtime.terminals.contains_key(&a));
    assert!(matches!(
        registry
            .runtime
            .terminals
            .get_mut(&b)
            .unwrap()
            .status()
            .unwrap(),
        Status::Running
    ));
    registry.close(session, true).unwrap();
    assert!(registry.runtime.terminals.is_empty());
    assert!(registry.workspace.sessions.is_empty());
    // Archival preserves observed running flags, without resurrecting PTYs in Rust.
    let tab_archive = registry.workspace.archives[0].id;
    let session_archive = registry.workspace.archives[1].id;
    registry.restore_archive(session_archive).unwrap();
    registry.restore_archive(tab_archive).unwrap();
    assert!(registry.workspace.sessions[0]
        .tabs
        .iter()
        .all(|tab| tab.resume_on_start));
    assert!(registry.runtime.terminals.is_empty());
    assert!(directory.0.is_dir());
}

fn read_line(registry: &SessionRegistry, tab: u64, receive: &mpsc::Receiver<Output>) -> String {
    let mut collected = Vec::new();
    loop {
        let Output::Data { seq, bytes } = receive.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("Expected fixture output")
        };
        collected.extend(bytes);
        registry.runtime.terminals[&tab].acknowledge(seq).unwrap();
        if collected.ends_with(b"\n") {
            return String::from_utf8(collected).unwrap().trim().to_owned();
        }
    }
}

#[cfg(unix)]
#[test]
fn tab_config_launches_direct_args_overrides_default_directory_and_explicit_shell() {
    let old_directory = Directory::new();
    let new_directory = Directory::new();
    let mut registry = SessionRegistry::default();
    let session = registry
        .create("Session".into(), old_directory.path())
        .unwrap()
        .selected_id
        .unwrap();
    let a = registry.workspace.sessions[0].tabs[0].id;
    let mut config = TabConfig {
            executable: Some("python3".into()),
            args: vec!["-u".into(), "-c".into(), "import os,sys,json,time; print(json.dumps([os.getcwd(),sys.argv[1],os.environ['TAB_VALUE'],'PATH' in os.environ,os.environ['ONGLEET_SESSION_ID'],os.environ['ONGLEET_PROJECT_ID'],os.environ['ONGLEET_TAB_ID']]),flush=True); input(); print(os.getcwd(),flush=True); time.sleep(60)".into(), "literal; echo $(shell-syntax)".into()],
            env: BTreeMap::from([("TAB_VALUE".into(), "explicit".into()), ("ONGLEET_SESSION_ID".into(), "999".into()), ("ONGLEET_PROJECT_ID".into(), "999".into()), ("ONGLEET_TAB_ID".into(), "999".into())]), ..Default::default()
        };
    registry.configure_tab(a, config.clone()).unwrap();
    let (channel, receive) = output();
    registry.start(a, 80, 24, channel).unwrap();
    let payload: serde_json::Value =
        serde_json::from_str(&read_line(&registry, a, &receive)).unwrap();
    assert_eq!(
        payload,
        serde_json::json!([
            old_directory.path(),
            "literal; echo $(shell-syntax)",
            "explicit",
            true,
            session.to_string(),
            registry.workspace.sessions[0].project_id.to_string(),
            a.to_string()
        ])
    );
    registry
        .update(session, "Updated".into(), new_directory.path())
        .unwrap();
    registry.runtime.terminals[&a]
        .queue_input(b"\n".to_vec())
        .unwrap()
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    assert_eq!(read_cwd(&registry, a, &receive), old_directory.path());
    registry.create_tab(session).unwrap();
    let b = registry.workspace.sessions[0].selected_tab_id.unwrap();
    registry.configure_tab(b, config.clone()).unwrap();
    let (channel, receive) = output();
    registry.start(b, 80, 24, channel).unwrap();
    let payload: serde_json::Value =
        serde_json::from_str(&read_line(&registry, b, &receive)).unwrap();
    assert_eq!(payload[0], new_directory.path());
    config.cwd_override = Some(old_directory.path());
    registry.create_tab(session).unwrap();
    let c = registry.workspace.sessions[0].selected_tab_id.unwrap();
    registry.configure_tab(c, config).unwrap();
    let (channel, receive) = output();
    registry.start(c, 80, 24, channel).unwrap();
    let payload: serde_json::Value =
        serde_json::from_str(&read_line(&registry, c, &receive)).unwrap();
    assert_eq!(payload[0], old_directory.path());
    let saved_env = registry.workspace.sessions[0].tabs[0].terminal_config().env;
    assert_eq!(saved_env.len(), 4);
    assert_eq!(saved_env["ONGLEET_SESSION_ID"], "999");
    assert_eq!(saved_env["ONGLEET_PROJECT_ID"], "999");
    assert_eq!(saved_env["ONGLEET_TAB_ID"], "999");
    registry.create_tab(session).unwrap();
    let d = registry.workspace.sessions[0].selected_tab_id.unwrap();
    registry
        .configure_tab(
            d,
            TabConfig {
                shell_command: Some("printf '%s\\n' explicit-shell".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let (channel, receive) = output();
    registry.start(d, 80, 24, channel).unwrap();
    assert_eq!(read_line(&registry, d, &receive), "explicit-shell");
    assert!(registry
        .configure_tab(
            d,
            TabConfig {
                env: BTreeMap::from([("INVALID=KEY".into(), "value".into())]),
                ..Default::default()
            }
        )
        .is_err());
    registry.shutdown(true).unwrap();
}

#[test]
fn new_tab_names_avoid_open_sibling_collisions() {
    let directory = Directory::new();
    let mut registry = SessionRegistry::default();
    let session = registry
        .create("Names".into(), directory.path())
        .unwrap()
        .selected_id
        .unwrap();
    let create = |registry: &mut SessionRegistry, session| {
        let state = registry
            .create_typed_tab(session, "Bash".into(), TabConfig::default())
            .unwrap();
        let session = state.sessions.iter().find(|w| w.id == session).unwrap();
        let tab = session
            .tabs
            .iter()
            .find(|t| Some(t.id) == session.selected_tab_id)
            .unwrap();
        (tab.id, tab.name.clone())
    };
    let (first, name) = create(&mut registry, session);
    assert_eq!(name, "Bash");
    registry.rename_tab(first, "Bash 2".into()).unwrap();
    assert_eq!(create(&mut registry, session).1, "Bash");
    assert_eq!(create(&mut registry, session).1, "Bash 3");
    registry.close_tab(first, false).unwrap();
    assert_eq!(create(&mut registry, session).1, "Bash 2");
    let other = registry
        .create("Other".into(), directory.path())
        .unwrap()
        .selected_id
        .unwrap();
    assert_eq!(create(&mut registry, other).1, "Bash");
}

#[cfg(unix)]
#[test]
fn reload_connect_reuses_live_session_and_never_starts_stopped_tabs() {
    let directory = Directory::new();
    let mut registry = SessionRegistry::default();
    let session = registry
        .create("Reload".into(), directory.path())
        .unwrap()
        .selected_id
        .unwrap();
    let tab = registry.snapshot().sessions[0].selected_tab_id.unwrap();
    let (channel, _) = output();
    assert!(registry
        .connect(tab, 80, 24, channel, false)
        .unwrap()
        .is_none());
    let (channel, receive) = output();
    let first = start_test(&mut registry, tab, directory.path(), channel);
    let initial = receive.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(initial, Output::Data { .. }));
    let (channel, _) = output();
    let connection = registry
        .connect(tab, 90, 30, channel, true)
        .unwrap()
        .unwrap();
    assert_eq!(connection.id, first);
    assert!(connection.replay);
    assert_eq!(registry.runtime.terminals.len(), 1);
    assert_eq!(registry.snapshot().selected_id, Some(session));
    registry.shutdown(true).unwrap();
}

#[test]
fn yaml_types_reload_without_changing_existing_openings() {
    let data = Directory::new();
    let config_directory = Directory::new();
    let directory = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    let session = registry
        .create("Types".into(), directory.path())
        .unwrap()
        .selected_id
        .unwrap();
    let types = crate::actions::load(&config_directory.0).unwrap();
    let state = registry
        .create_typed_tab(session, types[0].name.clone(), types[0].terminal_config())
        .unwrap();
    let first = state.sessions[0].selected_tab_id.unwrap();
    let config_path = config_directory.0.join("actions.yaml");
    let updated = "actions:\n  - id: bash\n    name: Custom\n    kind: terminal\n    config:\n      executable: /bin/echo\n      args: ['literal; text']\n";
    fs::write(&config_path, updated).unwrap();
    let types = crate::actions::load(&config_directory.0).unwrap();
    let state = registry
        .create_typed_tab(session, types[0].name.clone(), types[0].terminal_config())
        .unwrap();
    let second = state.sessions[0].selected_tab_id.unwrap();
    assert_ne!(first, second);
    let original = state.sessions[0]
        .tabs
        .iter()
        .find(|t| t.id == first)
        .unwrap();
    assert_eq!(
        original.terminal_config().executable.as_deref(),
        Some("bash")
    );
    assert!(original.is_open && original.resume_on_start);
    fs::write(&config_path, "invalid: [").unwrap();
    assert!(crate::actions::load(&config_directory.0).is_err());
    assert_eq!(fs::read_to_string(&config_path).unwrap(), "invalid: [");
    drop(registry);
    let restored = SessionRegistry::open(&data.0).unwrap();
    let saved = restored.workspace.sessions[0]
        .tabs
        .iter()
        .find(|t| t.id == second)
        .unwrap();
    assert_eq!(saved.terminal_config().args, ["literal; text"]);
    assert_eq!(saved.name, "Custom");
}

#[cfg(unix)]
#[test]
fn sqlite_roundtrip_restores_definitions_openings_selection_and_only_running_resume_flags() {
    let data = Directory::new();
    let directory = Directory::new();
    let (expected, session, live, stopped, closed);
    {
        let mut registry = SessionRegistry::open(&data.0).unwrap();
        session = registry
            .create("Saved session".into(), directory.path())
            .unwrap()
            .selected_id
            .unwrap();
        live = registry.workspace.sessions[0].selected_tab_id.unwrap();
        registry
            .rename_tab(live, "Development server".into())
            .unwrap();
        let (channel, receive) = output();
        start_test(&mut registry, live, directory.path(), channel);
        assert_eq!(read_cwd(&registry, live, &receive), directory.path());
        registry.create_tab(session).unwrap();
        stopped = registry.workspace.sessions[0].selected_tab_id.unwrap();
        registry
            .configure_tab(
                stopped,
                TabConfig {
                    executable: Some("test-command".into()),
                    args: vec!["literal;argument".into()],
                    env: BTreeMap::from([("PORT".into(), "3456".into())]),
                    ..Default::default()
                },
            )
            .unwrap();
        registry.create_tab(session).unwrap();
        closed = registry.workspace.sessions[0].selected_tab_id.unwrap();
        registry
            .rename_tab(closed, "Available later".into())
            .unwrap();
        registry.close_tab(closed, false).unwrap();
        registry.select_tab(live).unwrap();
        registry.reorder_tab(live, 1).unwrap();
        registry
            .create("Other session".into(), directory.path())
            .unwrap();
        registry.select(session).unwrap();
        registry.reorder(session, 1).unwrap();
        registry.shutdown(true).unwrap();
        expected = serde_json::to_value(registry.snapshot()).unwrap();
    }
    let mut restored = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(serde_json::to_value(restored.snapshot()).unwrap(), expected);
    assert!(
        restored.runtime.terminals.is_empty(),
        "Loading metadata must not itself spawn disconnected PTYs"
    );
    let saved = restored
        .workspace
        .sessions
        .iter()
        .find(|w| w.id == session)
        .unwrap();
    assert_eq!(saved.selected_tab_id, Some(live));
    assert!(
        saved
            .tabs
            .iter()
            .find(|t| t.id == live)
            .unwrap()
            .resume_on_start
    );
    assert!(
        !saved
            .tabs
            .iter()
            .find(|t| t.id == stopped)
            .unwrap()
            .resume_on_start
    );
    let definition = saved.tabs.iter().find(|t| t.id == closed).unwrap();
    assert!(!definition.is_open && !definition.resume_on_start);
    assert_eq!(definition.name, "Available later");
    assert_eq!(
        saved
            .tabs
            .iter()
            .find(|t| t.id == stopped)
            .unwrap()
            .terminal_config()
            .env
            .len(),
        1
    );
    restored.open_tab(closed).unwrap();
    assert!(
        restored
            .workspace
            .sessions
            .iter()
            .find(|w| w.id == session)
            .unwrap()
            .tabs
            .iter()
            .find(|t| t.id == closed)
            .unwrap()
            .resume_on_start
    );
    let old_max = restored.workspace.next_tab_id;
    restored.close(session, false).unwrap();
    restored
        .create_tab(restored.workspace.sessions[0].id)
        .unwrap();
    assert!(
        restored.workspace.next_tab_id > old_max,
        "Stable IDs cannot be reused after deletion and restart"
    );
}

#[test]
fn failed_terminal_spawn_keeps_startup_intent_across_restart() {
    let data = Directory::new();
    let directory = Directory::new();
    let tab;
    {
        let mut registry = SessionRegistry::open(&data.0).unwrap();
        registry
            .create("Retry launch".into(), directory.path())
            .unwrap();
        tab = registry.workspace.sessions[0].tabs[0].id;
        registry
            .configure_tab(
                tab,
                TabConfig {
                    executable: Some(
                        directory
                            .0
                            .join("missing-command")
                            .to_string_lossy()
                            .into_owned(),
                    ),
                    ..Default::default()
                },
            )
            .unwrap();
        let (channel, _) = output();
        assert!(registry.start(tab, 80, 24, channel).is_err());
        registry.shutdown(true).unwrap();
    }
    let mut restored = SessionRegistry::open(&data.0).unwrap();
    assert!(restored.workspace.sessions[0].tabs[0].resume_on_start);
    assert!(restored.runtime.terminals.is_empty());
    // Explicitly closing the failed opening still cancels its startup intent.
    restored.close_tab(tab, false).unwrap();
    restored.shutdown(true).unwrap();
    drop(restored);
    let restored = SessionRegistry::open(&data.0).unwrap();
    assert!(!restored.workspace.sessions[0].tabs[0].resume_on_start);
}

#[cfg(unix)]
#[test]
fn codex_launch_failure_retries_saved_conversation_after_restart_unless_explicitly_stopped() {
    use std::os::unix::fs::PermissionsExt;
    for explicitly_stop in [false, true] {
        let data = Directory::new();
        let commands = Directory::new();
        let tab;
        {
            let mut registry = SessionRegistry::open(&data.0).unwrap();
            registry
                .create("Codex retry".into(), commands.path())
                .unwrap();
            let session = registry.workspace.sessions[0].id;
            tab = registry.workspace.sessions[0].tabs[0].id;
            let mapping = data.0.join(format!("codex-sessions/{session}/{tab}.json"));
            fs::create_dir_all(mapping.parent().unwrap()).unwrap();
            fs::write(
                &mapping,
                r#"{"launch":"previous","conversation":"saved-conversation"}"#,
            )
            .unwrap();
            registry
                .configure_tab(
                    tab,
                    TabConfig {
                        executable: Some("ong-codex".into()),
                        args: vec!["--no-restart".into()],
                        env: BTreeMap::from([("PATH".into(), commands.path())]),
                        ..Default::default()
                    },
                )
                .unwrap();
            let (channel, receive) = output();
            let terminal = registry.start(tab, 80, 24, channel).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut bytes = Vec::new();
            loop {
                if let Ok(Output::Data { seq, bytes: chunk }) =
                    receive.recv_timeout(Duration::from_millis(20))
                {
                    bytes.extend(chunk);
                    registry.runtime.terminals[&tab].acknowledge(seq).unwrap();
                }
                if matches!(registry.status(terminal).unwrap(), Status::Exited { .. })
                    && String::from_utf8_lossy(&bytes).contains("Cannot start Codex")
                {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "{}",
                    String::from_utf8_lossy(&bytes)
                );
            }
            assert!(registry.workspace.sessions[0].tabs[0].resume_on_start);
            if explicitly_stop {
                registry.close_terminal_session(terminal, true).unwrap();
            }
            registry.shutdown(true).unwrap();
        }
        let fake = commands.0.join("codex");
        fs::write(&fake, "#!/bin/sh\nprintf 'ARG:%s\\n' \"$@\"\n").unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
        let mut restored = SessionRegistry::open(&data.0).unwrap();
        let retry = restored.workspace.sessions[0].tabs[0].resume_on_start;
        assert_eq!(retry, !explicitly_stop);
        let (channel, receive) = output();
        let attachment = restored.connect(tab, 80, 24, channel, retry).unwrap();
        if explicitly_stop {
            assert!(attachment.is_none());
            assert!(restored.runtime.terminals.is_empty());
        } else {
            let terminal = attachment.unwrap().id;
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut bytes = Vec::new();
            loop {
                if let Ok(Output::Data { seq, bytes: chunk }) =
                    receive.recv_timeout(Duration::from_millis(20))
                {
                    bytes.extend(chunk);
                    restored.runtime.terminals[&tab].acknowledge(seq).unwrap();
                }
                let status = restored.status(terminal).unwrap();
                if matches!(status, Status::Exited { code: 0 })
                    && String::from_utf8_lossy(&bytes).contains("ARG:saved-conversation")
                {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "{}",
                    String::from_utf8_lossy(&bytes)
                );
            }
            assert!(!restored.workspace.sessions[0].tabs[0].resume_on_start);
        }
        restored.shutdown(true).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn sqlite_stop_and_natural_exit_are_not_relaunched_and_missing_directories_are_retained() {
    let data = Directory::new();
    let directory = Directory::new();
    let (session, stopped, exited);
    {
        let mut registry = SessionRegistry::open(&data.0).unwrap();
        session = registry
            .create("Missing later".into(), directory.path())
            .unwrap()
            .selected_id
            .unwrap();
        stopped = registry.workspace.sessions[0].selected_tab_id.unwrap();
        let (channel, receive) = output();
        let session = start_test(&mut registry, stopped, directory.path(), channel);
        read_cwd(&registry, stopped, &receive);
        registry.close_terminal_session(session, true).unwrap();
        registry.create_tab(session).unwrap();
        exited = registry.workspace.sessions[0].selected_tab_id.unwrap();
        registry
            .configure_tab(
                exited,
                TabConfig {
                    executable: Some("python3".into()),
                    args: vec!["-c".into(), "raise SystemExit(9)".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        let (channel, _) = output();
        let session = registry.start(exited, 80, 24, channel).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Status::Exited { code } = registry.status(session).unwrap() {
                assert_eq!(code, 9);
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        registry.shutdown(true).unwrap();
    }
    fs::remove_dir(&directory.0).unwrap();
    let mut restored = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(
        restored.workspace.sessions[0].base_directory,
        directory.path()
    );
    assert!(restored.workspace.sessions[0]
        .tabs
        .iter()
        .all(|t| !t.resume_on_start));
    assert!(restored.workspace.sessions[0]
        .tabs
        .iter()
        .any(|t| t.id == stopped));
    let (channel, _) = output();
    assert!(restored.start(exited, 80, 24, channel).is_err());
    assert!(!directory.0.exists());
    restored
        .update(session, "Still here".into(), directory.path())
        .unwrap();
    assert_eq!(restored.workspace.sessions[0].name, "Still here");
}

#[test]
fn sqlite_failed_writes_preserve_previous_state_and_exclusive_lock_prevents_second_writer() {
    let data = Directory::new();
    let directory = Directory::new();
    let expected;
    {
        let mut registry = SessionRegistry::open(&data.0).unwrap();
        registry.create("Keep me".into(), directory.path()).unwrap();
        assert!(SessionRegistry::open(&data.0).is_err());
        let id = registry.workspace.sessions[0].id;
        expected = serde_json::to_value(registry.snapshot()).unwrap();
        registry.persistence.store().unwrap().reject_writes();
        let group = registry.workspace.projects[0].id;
        assert!(registry.fold_project(group, true).is_err());
        assert!(registry
            .update_project(group, "Failed rename".into(), directory.path())
            .is_err());
        assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), expected);
        assert!(registry
            .update(id, "Should roll back".into(), directory.path())
            .is_err());
        assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), expected);
        assert!(registry
            .create("Should not appear".into(), directory.path())
            .is_err());
        assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), expected);
    }
    let restored = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(serde_json::to_value(restored.snapshot()).unwrap(), expected);
}

#[test]
fn sqlite_transaction_rolls_back_after_partial_replacement_and_future_schema_is_not_reset() {
    let data = Directory::new();
    let directory = Directory::new();
    {
        let mut registry = SessionRegistry::open(&data.0).unwrap();
        registry.create("Keep".into(), directory.path()).unwrap();
        let expected = serde_json::to_value(registry.snapshot()).unwrap();
        let mut invalid = registry.persistence.last_saved().cloned().unwrap();
        invalid.snapshot.sessions[0].name = "Must roll back".into();
        invalid
            .snapshot
            .sessions
            .push(invalid.snapshot.sessions[0].clone());
        let store = registry.persistence.store_mut().unwrap();
        assert!(
            store.save(&invalid).is_err(),
            "Duplicate identity should fail after earlier statements executed"
        );
        assert_eq!(
            serde_json::to_value(store.load().unwrap().snapshot).unwrap(),
            expected
        );
    }
    {
        let connection = rusqlite::Connection::open(data.0.join("workspaces.sqlite3")).unwrap();
        connection.execute_batch("PRAGMA user_version=99;").unwrap();
    }
    assert!(SessionRegistry::open(&data.0).is_err());
    let connection = rusqlite::Connection::open(data.0.join("workspaces.sqlite3")).unwrap();
    assert_eq!(
        connection
            .query_row("SELECT name FROM sessions", [], |row| row
                .get::<_, String>(0))
            .unwrap(),
        "Keep"
    );
}

#[test]
fn plugin_tabs_restore_mixed_openings_and_unavailable_configuration_without_starting_ptys() {
    let directory = Directory::new();
    let mut registry = SessionRegistry::open(&directory.0).unwrap();
    registry.create("Mixed".into(), directory.path()).unwrap();
    let session = registry.workspace.sessions[0].id;
    let terminal = registry.workspace.sessions[0].tabs[0].id;
    registry
        .create_plugin_tab(
            session,
            "Files".into(),
            "files".into(),
            1,
            serde_json::json!({}),
        )
        .unwrap();
    let files = registry.workspace.next_tab_id;
    registry
        .create_plugin_tab(
            session,
            "PR".into(),
            "pull-request".into(),
            1,
            serde_json::json!({}),
        )
        .unwrap();
    let pr = registry.workspace.next_tab_id;
    registry
        .associate_pull_request(
            pr,
            Some(
                crate::core::pull_request_compat::Association::parse(
                    "https://github.com/example/repository/pull/42",
                    None,
                )
                .unwrap(),
            ),
        )
        .unwrap();
    assert!(registry
        .create_plugin_tab(
            session,
            "Invalid".into(),
            "files".into(),
            1,
            serde_json::json!({"folder": "relative"})
        )
        .is_err());
    assert!(registry
        .create_plugin_tab(
            session,
            "Future".into(),
            "terminal".into(),
            2,
            serde_json::json!({})
        )
        .is_err());
    assert_eq!(registry.workspace.sessions[0].tabs.len(), 3);
    assert!(!registry.workspace.sessions[0]
        .tabs
        .iter()
        .any(|t| t.resume_on_start));
    assert!(registry.runtime.terminals.is_empty());
    registry
        .configure_plugin_tab(
            files,
            serde_json::json!({"folder":directory.0.join("missing/retained").to_string_lossy().into_owned()}),
        )
        .unwrap();
    assert!(registry
        .configure_plugin_tab(files, serde_json::json!({"executable":"bash"}))
        .is_err());
    registry.reorder_tab(files, 0).unwrap();
    registry.close_tab(pr, false).unwrap();
    registry.select_tab(files).unwrap();
    // Simulate a plugin removed from a subsequent build, retaining opaque payloads.
    let tab = registry.workspace.sessions[0]
        .tabs
        .iter_mut()
        .find(|t| t.id == terminal)
        .unwrap();
    tab.kind = "removed-plugin".into();
    tab.config_version = 7;
    tab.config = serde_json::json!({"privateSetting":["preserved"]});
    registry.persist().unwrap();
    drop(registry);
    let mut restored = SessionRegistry::open(&directory.0).unwrap();
    let session = &restored.workspace.sessions[0];
    assert_eq!(session.selected_tab_id, Some(files));
    assert_eq!(session.tabs[0].id, files);
    assert_eq!(
        session.tabs[0].config["folder"],
        directory
            .0
            .join("missing/retained")
            .to_string_lossy()
            .into_owned()
    );
    assert_eq!(
        session.pull_request.as_ref().unwrap().repository,
        "example/repository"
    );
    assert_eq!(session.pull_request.as_ref().unwrap().number, 42);
    let unknown = session.tabs.iter().find(|t| t.id == terminal).unwrap();
    assert_eq!(unknown.config_version, 7);
    assert_eq!(unknown.config["privateSetting"][0], "preserved");
    assert!(!session.tabs.iter().find(|t| t.id == pr).unwrap().is_open);
    assert!(restored.runtime.terminals.is_empty());
    assert!(restored.open_tab(terminal).is_err());
    restored.open_tab(pr).unwrap();
    assert!(
        !restored.workspace.sessions[0]
            .tabs
            .iter()
            .find(|t| t.id == pr)
            .unwrap()
            .resume_on_start
    );
    restored.close_tab(files, false).unwrap();
    assert!(
        restored.workspace.sessions[0]
            .tabs
            .iter()
            .find(|t| t.id == terminal)
            .unwrap()
            .is_open
    );
}

#[test]
fn deleted_tab_stays_removed_after_reload_without_affecting_siblings_or_directory() {
    let directory = Directory::new();
    let marker = directory.0.join("keep.txt");
    fs::write(&marker, "untouched").unwrap();
    let (session, removed, sibling);
    {
        let mut registry = SessionRegistry::open(&directory.0).unwrap();
        session = registry
            .create("Session".into(), directory.path())
            .unwrap()
            .selected_id
            .unwrap();
        sibling = registry.workspace.sessions[0].tabs[0].id;
        registry.create_tab(session).unwrap();
        removed = registry.workspace.sessions[0].selected_tab_id.unwrap();
        registry.delete_tab(removed, false).unwrap();
        assert_eq!(
            registry.workspace.sessions[0].selected_tab_id,
            Some(sibling)
        );
        assert!(registry.open_tab(removed).is_err());
        assert!(registry.delete_tab(removed, false).is_err());
    }
    let mut registry = SessionRegistry::open(&directory.0).unwrap();
    let saved = &registry.workspace.sessions[0];
    assert_eq!(saved.id, session);
    assert_eq!(saved.tabs.len(), 1);
    assert_eq!(saved.tabs[0].id, sibling);
    assert_eq!(saved.tabs[0].display_order, 0);
    assert_eq!(saved.selected_tab_id, Some(sibling));
    assert!(registry.open_tab(removed).is_err());
    assert_eq!(fs::read_to_string(marker).unwrap(), "untouched");
}

#[test]
fn files_location_and_editor_restore_together_and_back_clears_only_the_editor() {
    let data = Directory::new();
    let workspace = Directory::new();
    let file = workspace.0.join("saved.txt");
    std::fs::write(&file, "unchanged saved text").unwrap();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    registry
        .create("Files restore".into(), workspace.path())
        .unwrap();
    let session = registry.workspace.sessions[0].id;
    registry
        .create_plugin_tab(
            session,
            "Files".into(),
            "files".into(),
            1,
            serde_json::json!({}),
        )
        .unwrap();
    let tab = registry.workspace.next_tab_id;
    registry
        .patch_plugin_config(
            tab,
            serde_json::json!({"editorFile":file.to_str().unwrap()}),
        )
        .unwrap();
    // A listing update must not erase the remembered editor.
    registry
        .patch_plugin_config(tab, serde_json::json!({"folder":workspace.path()}))
        .unwrap();
    assert!(registry
        .patch_plugin_config(tab, serde_json::json!({"editorFile":"relative.txt"}))
        .is_err());
    drop(registry);
    let mut restored = SessionRegistry::open(&data.0).unwrap();
    let config = restored.open_plugin_tab(tab).unwrap().config.clone();
    assert_eq!(config["folder"], workspace.path());
    assert_eq!(config["editorFile"], file.to_str().unwrap());
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "unchanged saved text"
    );
    restored
        .patch_plugin_config(tab, serde_json::json!({"editorFile":null}))
        .unwrap();
    drop(restored);
    let restored = SessionRegistry::open(&data.0).unwrap();
    let config = &restored.open_plugin_tab(tab).unwrap().config;
    assert_eq!(config["folder"], workspace.path());
    assert!(config["editorFile"].is_null());
    assert!(restored.runtime.terminals.is_empty());
}

#[test]
fn plugin_namespaces_conflict_bound_owners_and_survive_archive_restart() {
    let data = Directory::new();
    let workspace = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    registry.create("SDK".into(), workspace.path()).unwrap();
    let session = registry.workspace.sessions[0].id;
    registry
        .create_plugin_tab(
            session,
            "Files".into(),
            "files".into(),
            1,
            serde_json::json!({}),
        )
        .unwrap();
    let tab = registry.workspace.next_tab_id;
    let first = registry
        .replace_plugin_data(
            session,
            None,
            "files",
            0,
            1,
            serde_json::json!({"shared":"original"}),
        )
        .unwrap();
    assert_eq!(first.revision, 1);
    let shared = registry
        .read_plugin_data(session, None, "files")
        .unwrap()
        .unwrap();
    assert_eq!(shared.revision, 1);
    assert_eq!(shared.value["shared"], "original");
    assert!(registry
        .read_plugin_data(session, Some(tab), "files")
        .unwrap()
        .is_none());
    assert!(registry
        .read_plugin_data(session, None, "files.settings")
        .unwrap()
        .is_none());
    assert!(registry.read_plugin_data(u64::MAX, None, "files").is_err());
    assert!(registry
        .read_plugin_data(session, Some(u64::MAX), "files")
        .is_err());
    assert!(registry
        .replace_plugin_data(
            session,
            None,
            "files",
            0,
            1,
            serde_json::json!({"shared":"stale"})
        )
        .unwrap_err()
        .contains("revision_conflict"));
    registry
        .replace_plugin_data(
            session,
            Some(tab),
            "unknown-plugin",
            0,
            3,
            serde_json::json!({"opaque":[1,2,3]}),
        )
        .unwrap();
    registry
        .replace_plugin_data(
            session,
            None,
            "large",
            0,
            1,
            serde_json::json!("x".repeat(40_000)),
        )
        .unwrap();
    assert!(registry
        .replace_plugin_data(
            session,
            None,
            "other",
            0,
            1,
            serde_json::json!("x".repeat(30_000))
        )
        .is_err());
    assert!(!registry.workspace.sessions[0]
        .plugin_data
        .contains_key("other"));
    registry.close_tab(tab, true).unwrap();
    registry.open_tab(tab).unwrap();
    registry.delete_tab(tab, true).unwrap();
    let archive = registry.workspace.archives.last().unwrap().id;
    drop(registry);
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    registry.restore_archive(archive).unwrap();
    assert_eq!(
        registry.workspace.sessions[0].plugin_data["files"].value["shared"],
        "original"
    );
    let tab = registry.workspace.sessions[0]
        .tabs
        .iter()
        .find(|t| t.id == tab)
        .unwrap();
    assert_eq!(tab.plugin_data["unknown-plugin"].version, 3);
    assert_eq!(
        tab.plugin_data["unknown-plugin"].value,
        serde_json::json!({"opaque":[1,2,3]})
    );
}

#[test]
fn split_layout_preserves_selections_and_collapses_empty_groups() {
    let directory = Directory::new();
    let data = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    let id = registry
        .create("Split".into(), directory.path())
        .unwrap()
        .selected_id
        .unwrap();
    let a = registry.workspace.sessions[0].selected_tab_id.unwrap();
    registry.create_tab(id).unwrap();
    let b = registry.workspace.sessions[0].selected_tab_id.unwrap();
    registry
        .set_tab_layout(id, Some("right".into()), vec![b], Some(a), 0.6)
        .unwrap();
    registry.select_tab(a).unwrap();
    assert_eq!(registry.workspace.sessions[0].layout().selected, Some(b));
    registry.select_tab(b).unwrap();
    assert_eq!(registry.workspace.sessions[0].layout().selected, Some(a));
    assert!(registry
        .set_tab_layout(id, Some("grid".into()), vec![b], Some(a), 0.5)
        .is_err());
    assert!(registry
        .set_tab_layout(id, Some("right".into()), vec![u64::MAX], Some(a), 0.5)
        .is_err());
    assert!(registry
        .set_tab_layout(id, Some("right".into()), vec![b], Some(a), f64::NAN)
        .is_err());
    drop(registry);
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(registry.workspace.sessions[0].layout().secondary, vec![b]);
    assert_eq!(registry.workspace.sessions[0].layout().ratio, Some(0.6));
    registry.close_tab(b, true).unwrap();
    assert!(registry.workspace.sessions[0].layout().direction.is_none());
    assert_eq!(registry.workspace.sessions[0].selected_tab_id, Some(a));
}

#[test]
fn split_layout_new_tabs_follow_active_group_without_durable_storage() {
    let directory = Directory::new();
    let mut registry = SessionRegistry::default();
    let id = registry
        .create("Split".into(), directory.path())
        .unwrap()
        .selected_id
        .unwrap();
    let a = registry.workspace.sessions[0].selected_tab_id.unwrap();
    registry.create_tab(id).unwrap();
    let b = registry.workspace.sessions[0].selected_tab_id.unwrap();
    registry
        .set_tab_layout(id, Some("below".into()), vec![b], Some(a), 0.5)
        .unwrap();
    registry.create_tab(id).unwrap();
    let c = registry.workspace.sessions[0].selected_tab_id.unwrap();
    assert_eq!(
        registry.workspace.sessions[0].layout().secondary,
        vec![b, c]
    );
    assert_eq!(registry.workspace.sessions[0].layout().selected, Some(a));
    registry.select_tab(a).unwrap();
    assert_eq!(registry.workspace.sessions[0].layout().selected, Some(c));
    registry
        .set_tab_layout(id, None, vec![], None, 0.5)
        .unwrap();
    assert!(registry.workspace.sessions[0].layout().direction.is_none());
    assert_eq!(registry.workspace.sessions[0].selected_tab_id, Some(a));
    assert_eq!(
        registry.workspace.sessions[0]
            .tabs
            .iter()
            .map(|t| t.id)
            .collect::<Vec<_>>(),
        vec![a, b, c]
    );
}

#[test]
fn opening_tabs_preserves_both_visible_selections_and_persists() {
    let directory = Directory::new();
    let data = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    registry
        .create("Background".into(), directory.path())
        .unwrap();
    let session = registry.workspace.sessions[0].id;
    let first = registry.workspace.sessions[0].selected_tab_id.unwrap();
    registry
        .create_plugin_tab(
            session,
            "Files".into(),
            "files".into(),
            1,
            serde_json::json!({}),
        )
        .unwrap();
    let second = registry.workspace.next_tab_id;
    assert_ne!(first, second);
    assert_eq!(registry.workspace.sessions[0].selected_tab_id, Some(first));
    registry
        .set_tab_layout(
            session,
            Some("right".into()),
            vec![second],
            Some(second),
            0.5,
        )
        .unwrap();
    registry.select_tab(second).unwrap();
    registry
        .create_plugin_tab(
            session,
            "Notes".into(),
            "files".into(),
            1,
            serde_json::json!({}),
        )
        .unwrap();
    let third = registry.workspace.next_tab_id;
    assert_eq!(registry.workspace.sessions[0].selected_tab_id, Some(second));
    assert_eq!(
        registry.workspace.sessions[0].layout().selected,
        Some(first)
    );
    assert_eq!(
        registry.workspace.sessions[0].layout().secondary,
        vec![second, third]
    );
    registry.close_tab(third, true).unwrap();
    registry.open_tab(third).unwrap();
    registry.open_tab(first).unwrap();
    assert_eq!(registry.workspace.sessions[0].selected_tab_id, Some(second));
    assert_eq!(
        registry.workspace.sessions[0].layout().selected,
        Some(first)
    );
    drop(registry);
    let restored = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(restored.workspace.sessions[0].selected_tab_id, Some(second));
    assert_eq!(
        restored.workspace.sessions[0].layout().selected,
        Some(first)
    );
    assert_eq!(
        restored.workspace.sessions[0].layout().secondary,
        vec![second, third]
    );
}
