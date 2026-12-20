use super::*;

#[test]
fn project_reordering_persists_without_changing_sessions_or_selection() {
    let data = Directory::new();
    let root = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    let first = registry.workspace.projects[0].id;
    registry
        .create_project("Second".into(), root.path())
        .unwrap();
    let second = registry.workspace.projects[1].id;
    registry
        .create_project("Third".into(), root.path())
        .unwrap();
    let third = registry.workspace.projects[2].id;
    registry
        .create_in_project(second, "Keep".into(), root.path())
        .unwrap();
    registry.fold_project(second, true).unwrap();
    let sessions = serde_json::to_value(&registry.snapshot().sessions).unwrap();
    let selected = registry.workspace.selected_id;
    registry.reorder_project(third, 0).unwrap();
    registry.reorder_project(first, 2).unwrap();
    assert!(registry.reorder_project(second, 3).is_err());
    assert!(registry.reorder_project(u64::MAX, 0).is_err());
    drop(registry);
    let restored = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(
        restored
            .workspace
            .projects
            .iter()
            .map(|p| (p.id, p.display_order))
            .collect::<Vec<_>>(),
        vec![(third, 0), (second, 1), (first, 2)]
    );
    assert!(restored.project(second).unwrap().collapsed);
    assert_eq!(restored.workspace.selected_id, selected);
    assert_eq!(
        serde_json::to_value(&restored.snapshot().sessions).unwrap(),
        sessions
    );
}

#[cfg(unix)]
#[test]
fn projects_persist_defaults_membership_and_folding_without_touching_directories_or_ptys() {
    let data = Directory::new();
    let first = Directory::new();
    let second = Directory::new();
    fs::write(first.0.join("keep"), "first").unwrap();
    fs::write(second.0.join("keep"), "second").unwrap();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    let group = registry
        .create_project("Projects".into(), first.path())
        .unwrap()
        .projects
        .last()
        .unwrap()
        .id;
    let session = registry
        .create_in_project(group, "Default path".into(), String::new())
        .unwrap()
        .selected_id
        .unwrap();
    assert_eq!(registry.workspace.sessions[0].base_directory, first.path());
    let tab = registry.workspace.sessions[0].selected_tab_id.unwrap();
    registry.configure_tab(tab, TabConfig { executable: Some("/usr/bin/python3".into()), args: vec!["-u".into(), "-c".into(), "import os,time; print(os.getcwd(),flush=True); input(); print(os.getcwd(),flush=True); time.sleep(60)".into()], ..Default::default() }).unwrap();
    let (channel, receive) = output();
    let terminal_id = registry.start(tab, 80, 24, channel).unwrap();
    assert_eq!(read_cwd(&registry, tab, &receive), first.path());
    registry.fold_project(group, true).unwrap();
    registry
        .update_project(group, "Renamed".into(), second.path())
        .unwrap();
    assert_eq!(registry.runtime.terminals[&tab].id, terminal_id);
    assert!(matches!(
        registry.status(terminal_id).unwrap(),
        Status::Running
    ));
    assert!(registry.close_project(group).is_err());
    registry.runtime.terminals[&tab]
        .queue_input(b"\n".to_vec())
        .unwrap()
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    assert_eq!(read_cwd(&registry, tab, &receive), first.path());
    let other = registry
        .create_in_project(group, "New root".into(), String::new())
        .unwrap()
        .selected_id
        .unwrap();
    assert_eq!(
        registry
            .workspace
            .sessions
            .iter()
            .find(|w| w.id == other)
            .unwrap()
            .base_directory,
        second.path()
    );
    registry
        .update_in_project(
            other,
            registry.workspace.projects[0].id,
            "Override".into(),
            first.path(),
        )
        .unwrap();
    registry.fold_project(group, true).unwrap();
    registry.select(session).unwrap();
    let mut expected = serde_json::to_value(registry.snapshot()).unwrap();
    assert!(expected["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["tabs"].as_array().unwrap())
        .any(|tab| tab["runtimePresent"] == true));
    for session in expected["sessions"].as_array_mut().unwrap() {
        for tab in session["tabs"].as_array_mut().unwrap() {
            tab.as_object_mut().unwrap().remove("runtimePresent");
        }
    }
    registry.shutdown(true).unwrap();
    drop(registry);
    let mut restored = SessionRegistry::open(&data.0).unwrap();
    assert!(restored
        .snapshot()
        .sessions
        .iter()
        .flat_map(|s| &s.tabs)
        .all(|tab| !tab.runtime_present));
    assert_eq!(serde_json::to_value(restored.snapshot()).unwrap(), expected);
    assert!(restored.project(group).unwrap().collapsed);
    restored.close(session, false).unwrap();
    restored.close_project(group).unwrap();
    assert_eq!(fs::read_to_string(first.0.join("keep")).unwrap(), "first");
    assert_eq!(fs::read_to_string(second.0.join("keep")).unwrap(), "second");
    assert_eq!(fs::read_dir(&first.0).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&second.0).unwrap().count(), 1);
    let next = restored
        .create_project("Next".into(), first.path())
        .unwrap()
        .projects
        .last()
        .unwrap()
        .id;
    assert!(next > group, "Deleted IDs must not reuse old action files");
}

#[test]
fn version_one_database_migrates_sessions_and_tabs_into_default_project() {
    let data = Directory::new();
    let directory = Directory::new();
    {
        let database = rusqlite::Connection::open(data.0.join("workspaces.sqlite3")).unwrap();
        database
            .execute_batch(include_str!("../../../migrations/001_metadata.sql"))
            .unwrap();
        database
            .execute(
                "INSERT INTO workspaces VALUES (7,'Original',?1,0,NULL)",
                [directory.path()],
            )
            .unwrap();
        database
            .execute(
                "INSERT INTO tab_definitions VALUES (12,7,'Saved','terminal',?1,0)",
                [r#"{"executable":"printf","args":["literal; 日本語"],"env":{"PORT":"1234"}}"#],
            )
            .unwrap();
        database.execute_batch("INSERT INTO open_tabs VALUES (12,1); UPDATE workspaces SET selected_tab_id=12; UPDATE app_state SET selected_workspace_id=7,workspace_sequence=7,tab_sequence=12;").unwrap();
    }
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(registry.workspace.projects[0].name, "Default");
    assert_eq!(
        registry.workspace.projects[0].root_directory,
        directory.path()
    );
    assert_eq!(
        registry.workspace.sessions[0].project_id,
        registry.workspace.projects[0].id
    );
    assert_eq!(registry.workspace.selected_id, Some(7));
    let tab = &registry.workspace.sessions[0].tabs[0];
    assert_eq!(tab.id, 12);
    assert!(tab.is_open && tab.resume_on_start);
    assert_eq!(tab.terminal_config().args, ["literal; 日本語"]);
    assert_eq!(tab.terminal_config().env["PORT"], "1234");
    registry.fold_project(1, true).unwrap();
    drop(registry);
    let restored = SessionRegistry::open(&data.0).unwrap();
    assert!(restored.workspace.projects[0].collapsed);
    assert_eq!(restored.workspace.next_id, 7);
    assert_eq!(restored.workspace.next_tab_id, 12);
}

#[test]
fn failed_project_migration_rolls_back_schema_and_keeps_existing_rows() {
    let data = Directory::new();
    {
        let database = rusqlite::Connection::open(data.0.join("workspaces.sqlite3")).unwrap();
        database
            .execute_batch(include_str!("../../../migrations/001_metadata.sql"))
            .unwrap();
        // A broken legacy relationship must be reported, never silently reset.
        database
            .execute_batch(
                "PRAGMA foreign_keys=OFF; INSERT INTO workspaces VALUES (7,'Keep me','/missing/saved/directory',0,999);",
            )
            .unwrap();
    }
    assert!(SessionRegistry::open(&data.0)
        .err()
        .unwrap()
        .contains("invalid metadata relationships"));
    let database = rusqlite::Connection::open(data.0.join("workspaces.sqlite3")).unwrap();
    assert_eq!(
        database
            .query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        database
            .query_row("SELECT name FROM workspaces WHERE id=7", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "Keep me"
    );
    assert_eq!(
        database
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name='workgroups'",
                [],
                |r| r.get::<_, u32>(0)
            )
            .unwrap(),
        0
    );
}

#[cfg(unix)]
#[test]
fn new_session_uses_first_configured_action_and_rejects_invalid_yaml_atomically() {
    let data = Directory::new();
    let config = Directory::new();
    let root = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    let group = registry.workspace.projects[0].id;
    crate::actions::load_project(&config.0, group).unwrap();
    let path = crate::actions::project_path(&config.0, group);
    let action = serde_json::json!({"id":"custom", "name":"Project shell", "kind":"terminal", "config":{
        "executable":"/usr/bin/python3", "args":["-u","-c","import os,time; print(os.getcwd(),flush=True); time.sleep(60)"], "env":{"ACTION_TEST":"literal value"}
    }});
    fs::write(&path, serde_json::to_vec(&serde_json::json!({"actions":[action, {"id":"second","name":"Second action","kind":"terminal","config":{"executable":"/bin/false"}}]})).unwrap()).unwrap();
    let snapshot = registry
        .create_from_first_action(
            Some(group),
            "Project".into(),
            root.path(),
            &config.0,
            String::new(),
            true,
        )
        .unwrap();
    let session = &snapshot.sessions[0];
    assert_eq!(session.tabs.len(), 1);
    let tab = &session.tabs[0];
    assert_eq!(tab.name, "Project shell");
    assert_eq!(session.selected_tab_id, Some(tab.id));
    assert!(tab.is_open && tab.resume_on_start);
    assert_eq!(tab.terminal_config().env["ACTION_TEST"], "literal value");
    let (channel, receive) = output();
    registry
        .connect(tab.id, 80, 24, channel, tab.resume_on_start)
        .unwrap()
        .unwrap();
    assert_eq!(read_cwd(&registry, tab.id, &receive), root.path());
    fs::write(&path, "actions: []").unwrap();
    let expected = serde_json::to_value(registry.snapshot()).unwrap();
    assert!(registry
        .create_from_first_action(
            Some(group),
            "Rejected".into(),
            root.path(),
            &config.0,
            String::new(),
            true,
        )
        .is_err());
    assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), expected);
    registry.shutdown(true).unwrap();
    drop(registry);
    let restored = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(restored.workspace.sessions[0].tabs.len(), 1);
    assert_eq!(restored.workspace.sessions[0].tabs[0].name, "Project shell");
    assert_eq!(
        restored.workspace.sessions[0].tabs[0].terminal_config().env["ACTION_TEST"],
        "literal value"
    );
}

#[cfg(unix)]
#[test]
fn common_environment_is_loaded_for_new_launches_and_action_overrides_win() {
    let data = Directory::new();
    let config = Directory::new();
    let root = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    registry.set_actions_directory(config.0.clone());
    let group = registry.workspace.projects[0].id;
    crate::actions::load_project(&config.0, group).unwrap();
    let mut document = serde_json::json!({"env": {"COMMON": "first $HOME; a", "SHARED": "group", "EMPTY": "", "HOME": "/common-home"}, "actions": [{"id":"probe", "name":"Probe", "kind":"terminal", "config": {
        "executable":"/usr/bin/python3", "args":["-u","-c","import os,sys,json,time,tty; tty.setraw(0); report=lambda: print(json.dumps([os.getenv('COMMON'),os.getenv('SHARED'),os.getenv('EMPTY'),os.getenv('HOME'),'PATH' in os.environ]),flush=True); report(); sys.stdin.readline(); report(); time.sleep(60)"], "env":{"SHARED":"action"}
    }}]});
    crate::actions::save_project_yaml(&config.0, group, &document.to_string()).unwrap();
    let session = registry
        .create_from_first_action(
            Some(group),
            "Probe session".into(),
            root.path(),
            &config.0,
            String::new(),
            true,
        )
        .unwrap()
        .selected_id
        .unwrap();
    let tab = registry.workspace.sessions[0].selected_tab_id.unwrap();
    let (channel, receive) = output();
    let id = registry.start(tab, 80, 24, channel).unwrap();
    let expected = serde_json::json!(["first $HOME; a", "action", "", "/common-home", true]);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&read_line(&registry, tab, &receive)).unwrap(),
        expected
    );
    document["env"]["COMMON"] = "second".into();
    crate::actions::save_project_yaml(&config.0, group, &document.to_string()).unwrap();
    let saved = registry.workspace.sessions[0].tabs[0].terminal_config();
    assert_eq!(
        saved.env.len(),
        1,
        "Do not persist merged/inherited environments in tab metadata"
    );
    registry.runtime.terminals[&tab]
        .queue_input(b"\n".to_vec())
        .unwrap()
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&read_line(&registry, tab, &receive)).unwrap(),
        expected
    );
    let second = registry
        .create_typed_tab(session, "Another".into(), saved.clone())
        .unwrap()
        .sessions[0]
        .selected_tab_id
        .unwrap();
    let (channel, second_output) = output();
    registry.start(second, 80, 24, channel).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&read_line(&registry, second, &second_output))
            .unwrap(),
        serde_json::json!(["second", "action", "", "/common-home", true])
    );
    assert!(matches!(registry.status(id).unwrap(), Status::Running));
    registry.shutdown(true).unwrap();
    drop(registry);
    let restored = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(
        restored.workspace.sessions[0].tabs[0].terminal_config().env,
        saved.env
    );
    assert_eq!(
        crate::actions::parse_config(&crate::actions::read_project_yaml(&config.0, group).unwrap())
            .unwrap()
            .env["COMMON"],
        "second"
    );
}

#[test]
fn external_actions_resolve_context_without_tabs_and_default_skips_commands() {
    let data = Directory::new();
    let config = Directory::new();
    let root = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    let group = registry.workspace.projects[0].id;
    let document = serde_json::json!({"env":{"COMMON":"{{session.name}}","OVERRIDE":"group"},"actions":[
        {"id":"editor","name":"Editor","kind":"command","config":{"executable":"code","cwdOverride":"{{session.path}}","args":["--new-window","{{session.path}}","{{session.name}}"],"env":{"OVERRIDE":"action"}}},
        {"id":"bash","name":"Bash","kind":"terminal","config":{"executable":"bash"}}
    ]});
    crate::actions::save_project_yaml(&config.0, group, &document.to_string()).unwrap();
    let snapshot = registry
        .create_from_first_action(
            Some(group),
            "A ; $(literal) {{braces}}".into(),
            root.path(),
            &config.0,
            String::new(),
            true,
        )
        .unwrap();
    let id = snapshot.selected_id.unwrap();
    assert_eq!(snapshot.sessions[0].tabs[0].name, "Bash");
    let prepared = registry.prepare_external(id, "editor", &config.0).unwrap();
    assert_eq!(
        prepared.config.args,
        vec![
            "--new-window".to_string(),
            root.path(),
            "A ; $(literal) {{braces}}".into()
        ]
    );
    assert_eq!(prepared.config.env["COMMON"], "A ; $(literal) {{braces}}");
    assert_eq!(prepared.config.env["OVERRIDE"], "action");
    assert_eq!(prepared.config.env["SESSION_PATH"], root.path());
    assert_eq!(registry.workspace.sessions[0].tabs.len(), 1);
    assert!(registry.runtime.terminals.is_empty());
    assert!(registry.prepare_external(id, "bash", &config.0).is_err());
    assert!(registry.prepare_external(id, "absent", &config.0).is_err());
    let mut only_external = document;
    only_external["actions"].as_array_mut().unwrap().pop();
    crate::actions::save_project_yaml(&config.0, group, &only_external.to_string()).unwrap();
    assert!(registry
        .create_from_first_action(
            Some(group),
            "No default".into(),
            root.path(),
            &config.0,
            String::new(),
            true,
        )
        .is_err());
    assert_eq!(registry.workspace.sessions.len(), 1);
}

#[test]
fn session_configuration_and_pr_association_persist_without_opening_tabs() {
    let data = Directory::new();
    let root = Directory::new();
    let other_root = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    let project = registry.workspace.projects[0].id;
    let id = registry
        .create_in_project(project, "Original".into(), root.path())
        .unwrap()
        .selected_id
        .unwrap();
    let before = serde_json::to_value(registry.snapshot()).unwrap();
    assert!(registry
        .update_in_project(
            id,
            project,
            "Changed".into(),
            root.0.join("missing").to_string_lossy().into()
        )
        .is_err());
    assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), before);
    let next = registry
        .create_project("Other".into(), other_root.path())
        .unwrap();
    let other = next.projects.last().unwrap().id;
    let tabs = serde_json::to_value(&registry.workspace.sessions[0].tabs).unwrap();
    registry
        .update_in_project(id, other, "Updated".into(), other_root.path())
        .unwrap();
    let association = crate::core::pull_request_compat::Association::parse(
        "https://github.com/owner/repository/pull/42",
        None,
    )
    .unwrap();
    registry
        .associate_session_pull_request(id, Some(association))
        .unwrap();
    assert!(registry.runtime.terminals.is_empty());
    assert_eq!(
        serde_json::to_value(&registry.workspace.sessions[0].tabs).unwrap(),
        tabs
    );
    drop(registry);
    let mut restored = SessionRegistry::open(&data.0).unwrap();
    let session = &restored.workspace.sessions[0];
    assert_eq!(session.name, "Updated");
    assert_eq!(session.project_id, other);
    assert_eq!(session.base_directory, other_root.path());
    assert_eq!(session.pull_request.as_ref().unwrap().number, 42);
    assert!(restored
        .associate_session_pull_request(u64::MAX, None)
        .is_err());
    restored.associate_session_pull_request(id, None).unwrap();
    drop(restored);
    assert!(
        SessionRegistry::open(&data.0).unwrap().workspace.sessions[0]
            .pull_request
            .is_none()
    );
    assert!(!root.0.join("missing").exists());
}

#[test]
fn session_tags_persist_and_invalid_replacements_preserve_existing_tags() {
    let data = Directory::new();
    let root = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    let project = registry.workspace.projects[0].id;
    let id = registry
        .create_in_project(project, "Tagged".into(), root.path())
        .unwrap()
        .selected_id
        .unwrap();
    let tag = |name: &str, color: &str| SessionTag {
        indicators: Vec::new(),
        name: name.into(),
        dot: Some(color.into()),
        background: None,
        priority: 0,
    };
    let snapshot = registry
        .set_session_tags(id, vec![tag(" Ready ", "#AAbb22")])
        .unwrap();
    assert_eq!(snapshot.sessions[0].tags, vec![tag("Ready", "#aabb22")]);
    for invalid in [
        vec![tag("Bad", "red")],
        vec![tag("", "#112233")],
        vec![tag("Ready", "#112233"), tag("ready", "#445566")],
        vec![tag("Too many", "#112233"); 17],
    ] {
        assert!(registry.set_session_tags(id, invalid).is_err());
        assert_eq!(
            registry.snapshot().sessions[0].tags,
            vec![tag("Ready", "#aabb22")]
        );
    }
    drop(registry);
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(
        registry.snapshot().sessions[0].tags,
        vec![tag("Ready", "#aabb22")]
    );
    registry.close(id, true).unwrap();
    let archive_id = registry.workspace.archives[0].id;
    drop(registry);
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    let restored = registry.restore_archive(archive_id).unwrap();
    assert_eq!(restored.sessions[0].tags, vec![tag("Ready", "#aabb22")]);
    registry.set_session_tags(id, vec![]).unwrap();
    drop(registry);
    assert!(
        SessionRegistry::open(&data.0).unwrap().snapshot().sessions[0]
            .tags
            .is_empty()
    );
}

#[test]
fn individual_tag_updates_preserve_siblings_and_persist() {
    let data = Directory::new();
    let root = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    let project = registry.workspace.projects[0].id;
    let id = registry
        .create_in_project(project, "Tags".into(), root.path())
        .unwrap()
        .selected_id
        .unwrap();
    let tag = |name: &str, color: &str| SessionTag {
        indicators: Vec::new(),
        name: name.into(),
        dot: Some(color.into()),
        background: None,
        priority: 0,
    };
    registry
        .add_session_tag(id, tag("Backend", "#112233"))
        .unwrap();
    registry
        .add_session_tag(id, tag("Ready", "#445566"))
        .unwrap();
    let updated = registry
        .add_session_tag(id, tag(" READY ", "#AABBCC"))
        .unwrap();
    assert_eq!(
        updated.sessions[0].tags,
        vec![tag("Backend", "#112233"), tag("READY", "#aabbcc")]
    );
    assert!(registry
        .add_session_tag(id, tag("Ready", "invalid"))
        .is_err());
    assert!(registry.remove_session_tag(id, "".into()).is_err());
    registry.remove_session_tag(id, "missing".into()).unwrap();
    registry.remove_session_tag(id, " ready ".into()).unwrap();
    drop(registry);
    let restored = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(
        restored.snapshot().sessions[0].tags,
        vec![tag("Backend", "#112233")]
    );
}

#[test]
fn tag_styles_priority_and_name_uniqueness_share_one_persisted_list() {
    let data = Directory::new();
    let root = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    let project = registry.workspace.projects[0].id;
    let id = registry
        .create_in_project(project, "Tags".into(), root.path())
        .unwrap()
        .selected_id
        .unwrap();
    let tag = |name: &str, background: Option<&str>, dot: Option<&str>, priority| SessionTag {
        indicators: Vec::new(),
        name: name.into(),
        background: background.map(Into::into),
        dot: dot.map(Into::into),
        priority,
    };
    registry
        .add_session_tag(id, tag("Dot", None, Some("#112233"), 0))
        .unwrap();
    registry
        .add_session_tag(id, tag("Background", Some("#FFFFFF"), None, 5))
        .unwrap();
    registry
        .add_session_tag(id, tag("Both", Some("#112233"), Some("#AABBCC"), 10))
        .unwrap();
    registry
        .add_session_tag(id, tag(" DOT ", None, Some("#445566"), 20))
        .unwrap();
    let tags = registry.snapshot().sessions[0].tags.clone();
    assert_eq!(
        tags,
        vec![
            tag("DOT", None, Some("#445566"), 20),
            tag("Both", Some("#112233"), Some("#aabbcc"), 10),
            tag("Background", Some("#ffffff"), None, 5)
        ]
    );
    assert!(registry
        .add_session_tag(id, tag("Both", Some("red"), None, 100))
        .is_err());
    assert_eq!(registry.snapshot().sessions[0].tags, tags);
    drop(registry);
    let restored = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(restored.snapshot().sessions[0].tags, tags);
    let legacy: SessionTag = serde_json::from_str(r##"{"name":"Old","color":"#abcdef"}"##).unwrap();
    assert_eq!(legacy, tag("Old", None, Some("#abcdef"), 0));
}

#[test]
fn on_demand_setting_and_start_intent_survive_metadata_restart_without_a_runtime() {
    let data = Directory::new();
    let root = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    registry.create("Deferred".into(), root.path()).unwrap();
    let tab = registry.workspace.sessions[0].selected_tab_id.unwrap();
    registry
        .configure_tab(
            tab,
            TabConfig {
                executable: Some("deferred-process-must-not-launch".into()),
                load_on_demand: true,
                ..Default::default()
            },
        )
        .unwrap();
    let resume = registry.workspace.sessions[0].tabs[0].resume_on_start;
    assert!(registry.runtime.terminals.is_empty());
    drop(registry);
    let restored = SessionRegistry::open(&data.0).unwrap();
    let saved = &restored.snapshot().sessions[0].tabs[0];
    assert_eq!(saved.id, tab);
    assert_eq!(saved.config["loadOnDemand"], true);
    assert_eq!(saved.resume_on_start, resume);
    assert!(!saved.runtime_present);
    assert!(restored.runtime.terminals.is_empty());
}

#[test]
fn owned_tags_replace_by_key_and_close_preserves_independent_tags() {
    let data = Directory::new();
    let root = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    let project = registry.workspace.projects[0].id;
    let session_id = registry
        .create_in_project(project, "Tags".into(), root.path())
        .unwrap()
        .selected_id
        .unwrap();
    registry.create_tab(session_id).unwrap();
    registry.create_tab(session_id).unwrap();
    let tabs: Vec<_> = registry
        .workspace
        .sessions
        .iter()
        .find(|s| s.id == session_id)
        .unwrap()
        .tabs
        .iter()
        .map(|t| t.id)
        .collect();
    let first = tabs[tabs.len() - 2];
    let second = tabs[tabs.len() - 1];
    let tag = |name: &str| SessionTag {
        indicators: Vec::new(),
        name: name.into(),
        background: None,
        dot: None,
        priority: 0,
    };
    registry.add_session_tag(session_id, tag("Shared")).unwrap();
    registry
        .set_tab_tag(first, "status".into(), Some(tag("Shared")))
        .unwrap();
    registry
        .set_tab_tag(second, "status".into(), Some(tag("Shared")))
        .unwrap();
    registry
        .set_tab_tag(first, "status".into(), Some(tag("Updated")))
        .unwrap();
    let visible = |registry: &SessionRegistry| {
        registry
            .snapshot()
            .sessions
            .into_iter()
            .find(|s| s.id == session_id)
            .unwrap()
            .tags
            .into_iter()
            .map(|t| t.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(visible(&registry), vec!["Shared", "Updated", "Shared"]);
    assert!(registry
        .set_tab_tag(first, "status".into(), Some(tag("")))
        .is_err());
    assert_eq!(visible(&registry), vec!["Shared", "Updated", "Shared"]);
    drop(registry);
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(visible(&registry), vec!["Shared", "Updated", "Shared"]);
    registry.close_tab(first, true).unwrap();
    assert_eq!(visible(&registry), vec!["Shared", "Shared"]);
    assert!(registry
        .set_tab_tag(first, "status".into(), Some(tag("Late")))
        .is_err());
    registry.open_tab(first).unwrap();
    assert_eq!(visible(&registry), vec!["Shared", "Shared"]);
    registry
        .remove_session_tag(session_id, "Shared".into())
        .unwrap();
    assert_eq!(visible(&registry), vec!["Shared"]);
    registry.set_tab_tag(second, "status".into(), None).unwrap();
    registry.set_tab_tag(second, "status".into(), None).unwrap();
    assert!(visible(&registry).is_empty());
    registry
        .set_tab_tag(second, "status".into(), Some(tag("Archived")))
        .unwrap();
    registry.delete_tab(second, true).unwrap();
    assert!(visible(&registry).is_empty());
    let archive_id = registry.workspace.archives.last().unwrap().id;
    registry.restore_archive(archive_id).unwrap();
    assert!(visible(&registry).is_empty());
}

#[test]
fn session_description_persists_preserves_omitted_values_and_can_be_cleared() {
    let data = Directory::new();
    let root = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    registry.create("Context".into(), root.path()).unwrap();
    let id = registry.workspace.sessions[0].id;
    let project = registry.workspace.sessions[0].project_id;
    let description = "Investigate rendering\nContexte 日本語";
    registry
        .update_details(
            id,
            project,
            "Context".into(),
            root.path(),
            Some(description.into()),
        )
        .unwrap();
    registry.update(id, "Renamed".into(), root.path()).unwrap();
    assert!(registry
        .update_details(id, project, "".into(), root.path(), Some("Lost".into()))
        .is_err());
    drop(registry);
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    assert_eq!(registry.workspace.sessions[0].description, description);
    registry
        .update_details(
            id,
            project,
            "Renamed".into(),
            root.path(),
            Some(String::new()),
        )
        .unwrap();
    drop(registry);
    assert_eq!(
        SessionRegistry::open(&data.0).unwrap().workspace.sessions[0].description,
        ""
    );
}

#[test]
fn codex_summary_keeps_each_open_tabs_state_and_ignores_shared_tag_writes() {
    use crate::codex::Activity;
    let data = Directory::new();
    let root = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    let session = registry
        .create_in_project(
            registry.workspace.projects[0].id,
            "Summary".into(),
            root.path(),
        )
        .unwrap()
        .selected_id
        .unwrap();
    registry.create_tab(session).unwrap();
    registry.create_tab(session).unwrap();
    let tabs: Vec<_> = registry
        .workspace
        .sessions
        .iter_mut()
        .find(|s| s.id == session)
        .unwrap()
        .tabs
        .iter_mut()
        .map(|t| {
            t.resume_on_start = true;
            t.id
        })
        .collect();
    let first = tabs[tabs.len() - 2];
    let second = tabs[tabs.len() - 1];
    let summary = |registry: &SessionRegistry| {
        registry
            .snapshot()
            .sessions
            .into_iter()
            .find(|s| s.id == session)
            .unwrap()
            .tags
            .into_iter()
            .find(|t| t.name == "Codex")
    };
    registry
        .runtime
        .codex_activity
        .insert(first, Activity::Working);
    registry
        .runtime
        .codex_activity
        .insert(second, Activity::Question);
    registry
        .add_session_tag(
            session,
            SessionTag {
                name: "Codex".into(),
                dot: Some("#ffffff".into()),
                background: None,
                priority: 0,
                indicators: vec![],
            },
        )
        .unwrap();
    let tag = summary(&registry).unwrap();
    assert_eq!(
        tag.indicators
            .iter()
            .map(|i| (i.label.as_str(), i.count, i.color.as_str()))
            .collect::<Vec<_>>(),
        vec![("Question", 1, "#f59e0b"), ("Working", 1, "#60a5fa")]
    );
    assert_eq!(tag.indicators[0].members.len(), 1);
    registry
        .runtime
        .codex_activity
        .insert(second, Activity::Working);
    assert_eq!(summary(&registry).unwrap().indicators[0].count, 2);
    registry
        .runtime
        .codex_activity
        .insert(first, Activity::Idle);
    registry
        .runtime
        .codex_activity
        .insert(second, Activity::Idle);
    let tag = summary(&registry).unwrap();
    assert_eq!(
        (
            tag.indicators[0].label.as_str(),
            tag.indicators[0].count,
            tag.indicators[0].color.as_str()
        ),
        ("Idle", 2, "#22c55e")
    );
    registry
        .workspace
        .sessions
        .iter_mut()
        .find(|s| s.id == session)
        .unwrap()
        .tabs
        .iter_mut()
        .find(|t| t.id == first)
        .unwrap()
        .is_open = false;
    assert_eq!(summary(&registry).unwrap().indicators[0].count, 1);
    registry.runtime.codex_activity.remove(&second);
    assert!(summary(&registry).is_none());
}

#[test]
fn tab_notifications_are_isolated_acknowledged_on_focus_and_removed_on_close() {
    let data = Directory::new();
    let root = Directory::new();
    let mut registry = SessionRegistry::open(&data.0).unwrap();
    let project = registry.workspace.projects[0].id;
    let session = registry
        .create_in_project(project, "Notifications".into(), root.path())
        .unwrap()
        .selected_id
        .unwrap();
    registry.create_tab(session).unwrap();
    registry.create_tab(session).unwrap();
    let snapshot = registry.snapshot();
    let tabs = &snapshot
        .sessions
        .iter()
        .find(|s| s.id == session)
        .unwrap()
        .tabs;
    let first = tabs[tabs.len() - 2].id;
    let second = tabs[tabs.len() - 1].id;
    let unread = |registry: &SessionRegistry, id| {
        registry
            .snapshot()
            .sessions
            .iter()
            .flat_map(|s| &s.tabs)
            .find(|t| t.id == id)
            .unwrap()
            .notifications
            .values()
            .copied()
            .sum::<u32>()
    };
    registry
        .set_tab_notification(first, "response".into(), 2)
        .unwrap();
    registry
        .set_tab_notification(second, "review".into(), 1)
        .unwrap();
    registry
        .set_tab_notification(first, "response".into(), 3)
        .unwrap();
    assert_eq!(unread(&registry, first), 3);
    assert_eq!(unread(&registry, second), 1);
    assert!(registry.set_tab_notification(first, "".into(), 1).is_err());
    assert_eq!(unread(&registry, first), 3);
    assert!(!registry.set_tab_notification_focus(first, false).unwrap());
    assert_eq!(unread(&registry, first), 3);
    assert!(registry.set_tab_notification_focus(first, true).unwrap());
    assert!(!registry.set_tab_notification_focus(first, true).unwrap());
    assert_eq!(unread(&registry, first), 0);
    registry
        .set_tab_notification(first, "response".into(), 1)
        .unwrap();
    assert_eq!(unread(&registry, first), 0);
    assert!(registry.set_tab_notification_focus(first, false).unwrap());
    assert!(!registry.set_tab_notification_focus(first, false).unwrap());
    registry
        .set_tab_notification(first, "response".into(), 1)
        .unwrap();
    assert_eq!(unread(&registry, first), 1);
    registry.close_tab(first, true).unwrap();
    assert_eq!(unread(&registry, first), 0);
    assert_eq!(unread(&registry, second), 1);
    registry
        .set_tab_notification(second, "review".into(), 0)
        .unwrap();
    assert_eq!(unread(&registry, second), 0);
    assert!(registry
        .set_tab_notification(first, "late".into(), 1)
        .is_err());
}

#[test]
fn automated_input_waits_for_codex_startup_but_raw_shells_remain_available() {
    use crate::codex::Activity;
    let directory = Directory::new();
    let mut registry = SessionRegistry::open(&directory.0).unwrap();
    registry
        .create("Input gate".into(), directory.path())
        .unwrap();
    let tab = registry.workspace.sessions[0].tabs[0].id;
    registry.workspace.sessions[0].tabs[0].config["executable"] = serde_json::json!("bash");
    assert!(registry.ensure_agent_input_ready(tab).is_ok());
    registry.workspace.sessions[0].tabs[0].config["executable"] =
        serde_json::json!("/usr/bin/ong-codex");
    assert!(registry
        .ensure_agent_input_ready(tab)
        .unwrap_err()
        .contains("No input was written"));
    registry
        .runtime
        .codex_activity
        .insert(tab, Activity::Starting);
    assert!(registry.ensure_agent_input_ready(tab).is_err());
    registry
        .runtime
        .codex_activity
        .insert(tab, Activity::Stopped);
    assert!(registry.ensure_agent_input_ready(tab).is_err());
    registry.runtime.codex_activity.insert(tab, Activity::Idle);
    assert!(registry.ensure_agent_input_ready(tab).is_ok());
    registry
        .runtime
        .codex_activity
        .insert(tab, Activity::Working);
    assert!(registry.ensure_agent_input_ready(tab).is_ok());
}

#[test]
fn mixed_provider_activity_uses_independent_sidebar_groups() {
    use crate::codex::Activity;
    let mut registry = SessionRegistry::default();
    let root = Directory::new();
    registry.create("Mixed agents".into(), root.path()).unwrap();
    let session = registry.workspace.sessions[0].id;
    registry.create_tab(session).unwrap();
    registry.create_tab(session).unwrap();
    let tabs = &mut registry.workspace.sessions[0].tabs;
    tabs[0].config["executable"] = serde_json::json!("ong-codex");
    tabs[1].config["executable"] = serde_json::json!("ong-claude");
    tabs[2].config["executable"] = serde_json::json!("ong-opencode");
    for tab in tabs.iter_mut() {
        tab.resume_on_start = true;
    }
    let codex = tabs[0].id;
    let claude = tabs[1].id;
    let opencode = tabs[2].id;
    assert!(registry.ensure_agent_input_ready(opencode).is_err());
    registry
        .runtime
        .codex_activity
        .insert(opencode, Activity::Approval);
    registry
        .runtime
        .codex_activity
        .insert(codex, Activity::Working);
    registry
        .runtime
        .codex_activity
        .insert(claude, Activity::Question);
    let snapshot = registry.snapshot();
    let records = &snapshot.sessions[0].tabs;
    assert_eq!(
        records[0].program_status[0].state,
        crate::terminal_session::program_status::State::Working
    );
    assert_eq!(records[0].program_status[0].source, "hooks");
    assert_eq!(
        records[1].program_status[0].kind.as_deref(),
        Some("question")
    );
    assert_eq!(
        records[1].program_status[0].app.as_deref(),
        Some("claude-code")
    );
    let tags = &snapshot.sessions[0].tags;
    let codex_tag = tags.iter().find(|tag| tag.name == "Codex").unwrap();
    let claude_tag = tags.iter().find(|tag| tag.name == "Claude").unwrap();
    assert_eq!(
        records[2].program_status[0].app.as_deref(),
        Some("opencode")
    );
    let opencode_tag = tags.iter().find(|tag| tag.name == "OpenCode").unwrap();
    assert_eq!(opencode_tag.indicators[0].label, "Awaiting approval");
    assert_eq!(codex_tag.indicators.len(), 1);
    assert_eq!(codex_tag.indicators[0].label, "Working");
    assert_eq!(codex_tag.indicators[0].count, 1);
    assert_eq!(claude_tag.indicators.len(), 1);
    assert_eq!(claude_tag.indicators[0].label, "Question");
    assert_eq!(claude_tag.indicators[0].count, 1);
    registry.workspace.sessions[0].tabs[1].is_open = false;
    assert!(registry.snapshot().sessions[0]
        .tags
        .iter()
        .all(|tag| tag.name != "Claude"));
}
