use super::{PluginTab, Session, SessionRegistry, Snapshot, TabConfig};
use crate::storage::{MetadataUpdate, RestartState};

impl SessionRegistry {
    #[cfg(test)]
    pub fn create_tab(&mut self, session_id: u64) -> Result<Snapshot, String> {
        // Existing lifecycle fixtures explicitly work in the newly created terminal.
        self.insert_tab(session_id, None)?;
        self.select_tab(self.workspace.next_tab_id)
    }

    #[cfg(test)]
    pub fn create_typed_tab(
        &mut self,
        session_id: u64,
        name: String,
        config: TabConfig,
    ) -> Result<Snapshot, String> {
        self.create_plugin_tab(
            session_id,
            name,
            "terminal".into(),
            1,
            serde_json::to_value(config).map_err(|e| e.to_string())?,
        )?;
        self.select_tab(self.workspace.next_tab_id)
    }

    pub(super) fn insert_tab(
        &mut self,
        session_id: u64,
        template: Option<(String, TabConfig)>,
    ) -> Result<Snapshot, String> {
        let auto_start = template.is_some();
        let (name, config) = template.unwrap_or_else(|| {
            (
                format!("Terminal {}", self.workspace.next_tab_id + 1),
                TabConfig::default(),
            )
        });
        let snapshot = self.create_plugin_tab(
            session_id,
            name,
            "terminal".into(),
            1,
            serde_json::to_value(config).map_err(|e| e.to_string())?,
        )?;
        if !auto_start {
            self.persist_restart_flags(vec![RestartState {
                tab_id: self.workspace.next_tab_id,
                resume_on_start: false,
            }])?;
            return Ok(self.snapshot());
        }
        Ok(snapshot)
    }

    pub fn create_plugin_tab(
        &mut self,
        session_id: u64,
        name: String,
        kind: String,
        config_version: u32,
        config: serde_json::Value,
    ) -> Result<Snapshot, String> {
        self.create_plugin_tab_with_focus(session_id, name, kind, config_version, config, false)
    }

    /// UI openings select the new tab; control/SDK openings preserve selection.
    pub fn create_plugin_tab_with_focus(
        &mut self,
        session_id: u64,
        name: String,
        kind: String,
        config_version: u32,
        config: serde_json::Value,
        foreground: bool,
    ) -> Result<Snapshot, String> {
        self.ensure_session_available(session_id)?;
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err("Tab name is required".into());
        }
        self.plugins.validate(&kind, config_version, &config)?;
        let directory = &self
            .workspace
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .ok_or("Session is unavailable")?
            .base_directory;
        let config = self.plugins.initialize(&kind, config, directory)?;
        let auto_start = self.plugins.has_runtime(&kind);
        let session = self
            .workspace
            .sessions
            .iter_mut()
            .find(|w| w.id == session_id)
            .ok_or("Session is unavailable")?;
        let base_name = name;
        let mut name = base_name.clone();
        let mut suffix = 2;
        while session
            .tabs
            .iter()
            .any(|tab| tab.is_open && tab.name == name)
        {
            name = format!("{base_name} {suffix}");
            suffix += 1;
        }
        self.workspace.next_tab_id += 1;
        session.tabs.push(PluginTab {
            runtime_present: false,
            codex_activity: None,
            program_status: Vec::new(),
            notifications: Default::default(),
            plugin_data: Default::default(),
            kind,
            config_version,
            is_open: true,
            resume_on_start: auto_start,
            id: self.workspace.next_tab_id,
            name,
            display_order: session.tabs.len(),
            config,
        });
        let id = self.workspace.next_tab_id;
        session.open_layout_tab(id);
        if foreground {
            session.activate_layout_tab(id, false);
            session.normalize_layout();
        }
        self.persist()?;
        if self.workspace.selected_id != Some(session_id) {
            self.runtime
                .set_notification(id, "ongleet.tab-opened".into(), 1)?;
        }
        Ok(self.snapshot())
    }

    pub fn select_tab(&mut self, id: u64) -> Result<Snapshot, String> {
        let session = self.tab_session_mut(id)?;
        if !session.tabs.iter().find(|t| t.id == id).unwrap().is_open {
            return Err("Tab is not open".into());
        }
        let mut selected = session.clone();
        selected.activate_layout_tab(id, false);
        selected.normalize_layout();
        if session.selected_tab_id == selected.selected_tab_id
            && session.plugin_data == selected.plugin_data
        {
            return Ok(self.snapshot());
        }
        self.persist_update(MetadataUpdate::TabSelection {
            session_id: selected.id,
            tab_id: id,
            plugin_data: selected.plugin_data,
        })
    }

    pub fn rename_tab(&mut self, id: u64, name: String) -> Result<Snapshot, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Tab name is required".into());
        }
        let session = self.tab_session_mut(id)?;
        let tab = session.tabs.iter().find(|t| t.id == id).unwrap();
        if tab.name == name
            && tab
                .plugin_data
                .get("ongleet.title")
                .is_some_and(|entry| entry.value == serde_json::json!(true))
        {
            return Ok(self.snapshot());
        }
        let mut plugin_data = tab.plugin_data.clone();
        plugin_data.insert(
            "ongleet.title".into(),
            super::Namespace {
                version: 1,
                revision: 1,
                value: serde_json::json!(true),
            },
        );
        self.persist_update(MetadataUpdate::TabName {
            id,
            name: name.into(),
            plugin_data,
        })
    }

    pub fn patch_plugin_config(
        &mut self,
        id: u64,
        patch: serde_json::Value,
    ) -> Result<Snapshot, String> {
        let mut config = self.open_plugin_tab(id)?.config.clone();
        for (key, value) in patch
            .as_object()
            .ok_or("Configuration patch must be an object")?
        {
            config[key] = value.clone();
        }
        self.configure_plugin_tab(id, config)
    }

    pub fn configure_tab(&mut self, id: u64, config: TabConfig) -> Result<Snapshot, String> {
        self.configure_plugin_tab(id, serde_json::to_value(config).map_err(|e| e.to_string())?)
    }

    pub fn configure_plugin_tab(
        &mut self,
        id: u64,
        config: serde_json::Value,
    ) -> Result<Snapshot, String> {
        self.ensure_tab_available(id)?;
        let tab = self
            .tab_session(id)?
            .tabs
            .iter()
            .find(|t| t.id == id)
            .unwrap();
        self.plugins
            .validate(&tab.kind, tab.config_version, &config)?;
        if tab.config == config {
            return Ok(self.snapshot());
        }
        let version = tab.config_version;
        self.persist_update(MetadataUpdate::TabConfig {
            id,
            version,
            config,
        })
    }

    pub fn reorder_tab(&mut self, id: u64, position: usize) -> Result<Snapshot, String> {
        let session = self.tab_session_mut(id)?;
        let open_indices: Vec<_> = session
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.is_open)
            .map(|(index, _)| index)
            .collect();
        if position >= open_indices.len() {
            return Err("Invalid tab position".into());
        }
        let position = open_indices[position];
        let index = session.tabs.iter().position(|t| t.id == id).unwrap();
        if !session.tabs[index].is_open {
            return Err("Tab is not open".into());
        }
        let tab = session.tabs.remove(index);
        session.tabs.insert(position, tab);
        for (order, tab) in session.tabs.iter_mut().enumerate() {
            tab.display_order = order;
        }
        self.persist()
    }

    pub fn open_tab(&mut self, id: u64) -> Result<Snapshot, String> {
        self.ensure_tab_available(id)?;
        let session = self.tab_session(id)?;
        let tab = session.tabs.iter().find(|tab| tab.id == id).unwrap();
        self.plugins
            .validate(&tab.kind, tab.config_version, &tab.config)?;
        if tab.is_open {
            return Ok(self.snapshot());
        }
        let resume_on_start = self.plugins.has_runtime(&tab.kind);
        let mut opened = session.clone();
        let tab = opened.tabs.iter_mut().find(|tab| tab.id == id).unwrap();
        tab.is_open = true;
        tab.resume_on_start = resume_on_start;
        opened.open_layout_tab(id);
        opened.normalize_layout();
        self.persist_update(MetadataUpdate::OpenTab {
            session_id: opened.id,
            tab_id: id,
            resume_on_start,
            selected_tab_id: opened.selected_tab_id,
            session_data: opened.plugin_data,
        })
    }

    #[cfg(test)]
    pub fn delete_tab(&mut self, id: u64, confirmed: bool) -> Result<Snapshot, String> {
        let item = self.prepare_tab_closure(id, confirmed, true)?;
        self.finish_tab_closure(id, confirmed, item)
    }

    #[cfg(test)]
    pub fn close_tab(&mut self, id: u64, confirmed: bool) -> Result<Snapshot, String> {
        let item = self.prepare_tab_closure(id, confirmed, false)?;
        self.finish_tab_closure(id, confirmed, item)
    }

    pub(crate) fn prepare_tab_closure(
        &mut self,
        id: u64,
        confirmed: bool,
        archive: bool,
    ) -> Result<Option<super::archives::ArchivedItem>, String> {
        self.ensure_tab_available(id)?;
        let item = if archive {
            self.run_archive_maintenance();
            let mut parent = self.tab_session_mut(id)?.clone();
            let mut tab = parent.tabs.iter().find(|tab| tab.id == id).unwrap().clone();
            self.capture_restart_flags(std::slice::from_mut(&mut tab));
            tab.plugin_data.remove(super::TAB_TAG_NAMESPACE);
            let project = self.project(parent.project_id)?.clone();
            parent.tabs.clear();
            parent.selected_tab_id = None;
            Some(super::archives::ArchivedItem::Tab {
                session: parent,
                project,
                tab,
            })
        } else {
            None
        };
        self.prepare_terminal_closure(&[id], confirmed)?;
        Ok(item)
    }

    pub(crate) fn finish_tab_closure(
        &mut self,
        id: u64,
        confirmed: bool,
        item: Option<super::archives::ArchivedItem>,
    ) -> Result<Snapshot, String> {
        // Allocate the archive ID only at finalization: another session may
        // have been archived while this tab's workers were being cancelled.
        let archive = item.map(|item| self.prepare_archive(item)).transpose()?;
        self.cleanup_tab_runtime(id, confirmed)?;
        let mut closed = self.tab_session_mut(id)?.clone();
        closed.close_opening(id);
        if let Some(archive) = archive {
            self.record_archive(archive);
            closed.tabs.retain(|tab| tab.id != id);
            for (order, tab) in closed.tabs.iter_mut().enumerate() {
                tab.display_order = order;
            }
            *self.tab_session_mut(id)? = closed;
            // Archival changes definitions and archive records together. Its
            // structural transaction remains separate from ordinary tab close.
            self.persist()
        } else {
            let tab_data = closed
                .tabs
                .iter()
                .find(|tab| tab.id == id)
                .unwrap()
                .plugin_data
                .clone();
            self.persist_update(MetadataUpdate::CloseTab {
                session_id: closed.id,
                tab_id: id,
                selected_tab_id: closed.selected_tab_id,
                session_data: closed.plugin_data,
                tab_data,
            })
        }
    }

    fn cleanup_tab_runtime(&mut self, id: u64, confirmed: bool) -> Result<(), String> {
        self.cancel_plugin_work(id)?;
        if let Some(session) = self.runtime.terminals.get(&id) {
            self.terminate_session(session.id, confirmed)?;
        }
        self.runtime.sdk_attachments.remove(&id);
        self.runtime.tab_notifications.remove(&id);
        self.runtime.focused_tabs.remove(&id);
        self.runtime.completed_turns.remove(&id);
        Ok(())
    }
}

impl Session {
    fn close_opening(&mut self, id: u64) {
        let index = self.tabs.iter().position(|t| t.id == id).unwrap();
        self.tabs[index]
            .plugin_data
            .remove(super::TAB_TAG_NAMESPACE);
        self.tabs[index].is_open = false;
        self.tabs[index].resume_on_start = false;
        if self.selected_tab_id == Some(id) {
            self.selected_tab_id = self.tabs[index + 1..]
                .iter()
                .find(|t| t.is_open)
                .or_else(|| self.tabs[..index].iter().rev().find(|t| t.is_open))
                .map(|t| t.id);
        }
        self.normalize_layout();
    }
}

impl SessionRegistry {
    pub fn runtime_tab(&self, id: u64) -> Result<&PluginTab, String> {
        let tab = self.open_plugin_tab(id)?;
        if !self.plugins.has_runtime(&tab.kind) {
            return Err("Tab has no PTY runtime".into());
        }
        Ok(tab)
    }
    pub fn open_plugin_tab(&self, id: u64) -> Result<&PluginTab, String> {
        self.ensure_tab_available(id)?;
        let tab = self
            .workspace
            .sessions
            .iter()
            .flat_map(|s| &s.tabs)
            .find(|t| t.id == id && t.is_open)
            .ok_or("Open tab is unavailable")?;
        self.plugins
            .validate(&tab.kind, tab.config_version, &tab.config)?;
        Ok(tab)
    }
}
