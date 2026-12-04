use super::SessionRegistry;
use crate::storage::{MetadataUpdate, RestartState};
use crate::terminal_session::{Attachment, Launch, Output, Status, TerminalSession};
use tauri::ipc::Channel;

// Wrapper errors include missing Codex on PATH. Retain the existing intent to
// run, so the next application startup can retry after the environment is fixed.
pub(crate) fn retry_codex_on_start(tab: &crate::session::PluginTab, status: &Status) -> bool {
    tab.resume_on_start
        && tab
            .config
            .get("executable")
            .and_then(|value| value.as_str())
            == Some("ong-codex")
        && matches!(status, Status::Exited { code } if *code != 0)
}

impl SessionRegistry {
    pub fn connect(
        &mut self,
        tab_id: u64,
        cols: u16,
        rows: u16,
        output: Channel<Output>,
        start_if_stopped: bool,
    ) -> Result<Option<Attachment>, String> {
        self.runtime_tab(tab_id)?;
        if let Some(session) = self.terminals.get(&tab_id) {
            return session.attach(output).map(Some);
        }
        if !start_if_stopped {
            return Ok(None);
        }
        let id = self.start(tab_id, cols, rows, output)?;
        Ok(Some(Attachment {
            id,
            cols,
            rows,
            replay: false,
        }))
    }

    pub fn start(
        &mut self,
        tab_id: u64,
        cols: u16,
        rows: u16,
        output: Channel<Output>,
    ) -> Result<u64, String> {
        self.ensure_tab_available(tab_id)?;
        if self.terminals.contains_key(&tab_id) {
            return Err("Stop this tab's existing terminal session first".into());
        }
        let session = self
            .sessions
            .iter()
            .find(|w| w.tabs.iter().any(|t| t.id == tab_id))
            .ok_or("Tab is unavailable")?;
        if !session
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .unwrap()
            .is_open
        {
            return Err("Open this tab definition before starting it".into());
        }
        let tab = session.tabs.iter().find(|t| t.id == tab_id).unwrap();
        if !crate::plugins::has_runtime(&tab.kind) {
            return Err("This tab is not a terminal".into());
        }
        crate::plugins::validate(&tab.kind, tab.config_version, &tab.config)?;
        let config: super::TabConfig =
            serde_json::from_value(tab.config.clone()).map_err(|e| e.to_string())?;
        let (mut executable, mut args) = if let Some(command) = &config.shell_command {
            let (executable, args) = self.system.paths.shell_command(command);
            (Some(executable), args)
        } else {
            (config.executable.clone(), config.args.clone())
        };
        let mut env = if let Some(directory) = &self.actions_directory {
            let yaml = crate::actions::read_project_yaml_with(
                &self.system,
                directory,
                session.project_id,
            )?;
            crate::actions::parse_project_config(&yaml)?.env
        } else {
            std::collections::BTreeMap::new()
        };
        // Process environment < common project variables < action overrides.
        self.system
            .paths
            .merge_environment(&mut env, config.env.clone());
        let mut set_env = |key: &str, value: String| {
            self.system.paths.merge_environment(
                &mut env,
                std::collections::BTreeMap::from([(key.to_string(), value)]),
            );
        };
        // Stable launch context is reserved and cannot be overridden by project/action env.
        set_env("ONGLEET_SESSION_ID", session.id.to_string());
        set_env("ONGLEET_PROJECT_ID", session.project_id.to_string());
        set_env("ONGLEET_TAB_ID", tab_id.to_string());
        // Resolve the opt-in wrapper through the running image, including after
        // rebuilds unlink that image. Never depend on a separately built helper.
        if config.shell_command.is_none() && matches!(executable.as_deref(), Some("ong-codex")) {
            let data = self
                .data_directory
                .as_ref()
                .ok_or("Codex resume requires persisted application data")?;
            executable = Some(
                self.system
                    .paths
                    .executable()?
                    .to_string_lossy()
                    .into_owned(),
            );
            args.insert(0, crate::codex::WRAPPER_FLAG.into());
            set_env("ONGLEET_CODEX_DATA", data.to_string_lossy().into_owned());
            set_env(
                "ONGLEET_CODEX_HOOK_EXE",
                self.system
                    .paths
                    .executable()?
                    .to_string_lossy()
                    .into_owned(),
            );
        }
        let launch = Launch {
            executable,
            args,
            cwd: config
                .cwd_override
                .clone()
                .unwrap_or_else(|| session.base_directory.clone()),
            env,
            cols,
            rows,
        };
        self.next_terminal_id += 1;
        let id = self.next_terminal_id;
        let previous_history = if self.data_directory.is_some() {
            self.terminal_history(tab_id)?
        } else {
            String::new()
        };
        let mut session = match TerminalSession::spawn_with(
            self.system.terminal.as_ref(),
            self.system.paths.as_ref(),
            id,
            launch,
            output,
        ) {
            Ok(session) => session,
            Err(error) => {
                // A failed spawn is not an explicit stop. Record this start
                // request so a later application launch can retry it.
                self.persist_restart_flags(vec![RestartState {
                    tab_id,
                    resume_on_start: true,
                }])?;
                return Err(error);
            }
        };
        session.previous_history = previous_history;
        self.terminals.insert(tab_id, session);
        if let Err(error) = self.persist_restart_flags(vec![RestartState {
            tab_id,
            resume_on_start: true,
        }]) {
            let mut session = self.terminals.remove(&tab_id).unwrap();
            let _ = session.close();
            return Err(error);
        }
        Ok(id)
    }

    pub(super) fn terminate_session(&mut self, id: u64, confirmed: bool) -> Result<u64, String> {
        let key = self
            .terminals
            .iter()
            .find(|(_, s)| s.id == id)
            .map(|(key, _)| *key)
            .ok_or("Session is unavailable")?;
        if !confirmed
            && matches!(
                self.terminals.get_mut(&key).unwrap().status()?,
                Status::Running
            )
        {
            return Err("Explicit confirmation is required to terminate session processes".into());
        }
        self.terminals.get_mut(&key).unwrap().close()?;
        self.terminals.remove(&key);
        self.codex_activity.remove(&key);
        self.tab_notifications.remove(&key);
        self.focused_tabs.remove(&key);
        self.completed_turns.remove(&key);
        Ok(key)
    }

    /// Commit explicit stop intent before any irreversible runtime cleanup.
    /// Definitions stay available for retry if cleanup or final persistence fails.
    pub(super) fn prepare_terminal_closure(
        &mut self,
        tabs: &[u64],
        confirmed: bool,
    ) -> Result<(), String> {
        for tab in tabs {
            self.tab_session_mut(*tab)?;
            if let Some(terminal) = self.terminals.get_mut(tab) {
                if matches!(terminal.status()?, Status::Running) && !confirmed {
                    return Err(
                        "Explicit confirmation is required to terminate session processes".into(),
                    );
                }
            }
        }
        self.persist_restart_flags(
            tabs.iter()
                .map(|tab_id| RestartState {
                    tab_id: *tab_id,
                    resume_on_start: false,
                })
                .collect(),
        )?;
        Ok(())
    }

    #[cfg(test)]
    pub fn close_terminal_session(&mut self, id: u64, confirmed: bool) -> Result<(), String> {
        let tab = self
            .terminals
            .iter()
            .find(|(_, terminal)| terminal.id == id)
            .map(|(tab, _)| *tab)
            .ok_or("Session is unavailable")?;
        self.prepare_terminal_closure(&[tab], confirmed)?;
        self.terminate_session(id, confirmed)?;
        Ok(())
    }

    pub fn status(&mut self, id: u64) -> Result<Status, String> {
        let (tab_id, session) = self
            .terminals
            .iter_mut()
            .find(|(_, s)| s.id == id)
            .ok_or("Session is unavailable")?;
        let tab_id = *tab_id;
        let status = session.status()?;
        if self.cleanup_reservations.contains_key(&tab_id) || self.shutdown_reservation.is_some() {
            return Ok(status);
        }
        if matches!(status, Status::Exited { .. }) {
            let tab = self
                .tab_session(tab_id)?
                .tabs
                .iter()
                .find(|tab| tab.id == tab_id)
                .unwrap();
            if tab.resume_on_start && !retry_codex_on_start(tab, &status) {
                self.persist_restart_flags(vec![RestartState {
                    tab_id,
                    resume_on_start: false,
                }])?;
            }
        }
        if matches!(status, Status::Exited { .. })
            && self
                .codex_activity
                .get(&tab_id)
                .is_some_and(|s| *s != crate::codex::Activity::Stopped)
        {
            self.codex_activity
                .insert(tab_id, crate::codex::Activity::Stopped);
        }
        Ok(status)
    }

    /// Commit opening flag changes before publishing them. Even an empty change
    /// set needs a writable transaction before irreversible cleanup can proceed.
    pub(super) fn persist_restart_flags(&mut self, flags: Vec<RestartState>) -> Result<(), String> {
        let mut changed = Vec::new();
        for flag in flags {
            let tab = self
                .tab_session_mut(flag.tab_id)?
                .tabs
                .iter()
                .find(|tab| tab.id == flag.tab_id)
                .unwrap();
            if !tab.is_open {
                if flag.resume_on_start {
                    return Err("Open this tab definition before starting it".into());
                }
                continue;
            }
            let different = tab.resume_on_start != flag.resume_on_start;
            let saved = self.last_saved.as_ref().and_then(|metadata| {
                metadata
                    .snapshot
                    .sessions
                    .iter()
                    .flat_map(|session| &session.tabs)
                    .find(|tab| tab.id == flag.tab_id)
            });
            if different || saved.is_some_and(|tab| tab.resume_on_start != flag.resume_on_start) {
                changed.push(flag);
            }
        }
        self.commit_metadata_update(MetadataUpdate::RestartFlags(changed))
    }

    pub(super) fn preflight_shutdown(&mut self, confirmed: bool) -> Result<(), String> {
        self.ensure_not_shutting_down()?;
        if !confirmed {
            for session in self.terminals.values_mut() {
                if matches!(session.status()?, Status::Running) {
                    return Err(
                        "Explicit confirmation is required to terminate session processes".into(),
                    );
                }
            }
        }
        Ok(())
    }

    pub(super) fn prepare_shutdown(&mut self, confirmed: bool) -> Result<(), String> {
        self.preflight_shutdown(confirmed)?;
        // Persist the last running set before killing processes for app exit.
        // Explicit Stop and tab close clear the flag through their own paths.
        let mut flags: Vec<_> = self
            .sessions
            .iter()
            .flat_map(|session| session.tabs.iter())
            .filter(|tab| tab.is_open)
            .map(|tab| RestartState {
                tab_id: tab.id,
                resume_on_start: tab.resume_on_start,
            })
            .collect();
        for (tab_id, terminal) in &mut self.terminals {
            let status = terminal.status()?;
            let tab = self
                .sessions
                .iter()
                .flat_map(|session| &session.tabs)
                .find(|tab| tab.id == *tab_id)
                .unwrap();
            if matches!(status, Status::Exited { .. }) && !retry_codex_on_start(tab, &status) {
                if let Some(flag) = flags.iter_mut().find(|flag| flag.tab_id == *tab_id) {
                    flag.resume_on_start = false;
                }
            }
        }
        self.persist_restart_flags(flags)?;
        Ok(())
    }

    #[cfg(test)]
    pub fn shutdown(&mut self, confirmed: bool) -> Result<(), String> {
        self.prepare_shutdown(confirmed)?;
        self.finish_shutdown(confirmed)
    }

    pub(super) fn finish_shutdown(&mut self, confirmed: bool) -> Result<(), String> {
        let plugin_tabs: Vec<_> = self
            .plugin_jobs
            .keys()
            .copied()
            .chain(self.http_jobs.keys().map(|(tab, _)| *tab))
            .collect();
        self.cancel_plugin_jobs(&plugin_tabs)?;
        self.interactions.disconnect();
        self.file_watches.clear();
        self.sdk_attachments.clear();
        let ids: Vec<_> = self.terminals.values().map(|s| s.id).collect();
        for id in ids {
            self.terminate_session(id, confirmed)?;
        }
        self.shutdown_complete = true;
        Ok(())
    }
}
