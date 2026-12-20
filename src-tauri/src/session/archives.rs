//! Durable, plugin-independent archives. Purging only touches application-owned artifacts.
use super::{PluginTab, Project, Session, SessionRegistry, Snapshot};
use crate::terminal_session::Status;
use serde::{Deserialize, Serialize};

pub const RETENTION_SECONDS: u64 = 30 * 24 * 60 * 60;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Archive {
    pub version: u32,
    pub id: u64,
    pub archived_at: u64,
    pub purging: bool,
    pub item: ArchivedItem,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum ArchivedItem {
    Session {
        session: Session,
        project: Project,
    },
    Tab {
        session: Session,
        project: Project,
        tab: PluginTab,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveSummary {
    id: u64,
    kind: &'static str,
    name: String,
    session_name: String,
    project_name: String,
    archived_at: u64,
    expires_at: u64,
    purging: bool,
    restart_terminals: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveList {
    pub entries: Vec<ArchiveSummary>,
    pub cleanup_error: Option<String>,
}

pub fn now() -> Result<u64, String> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|time| time.as_secs())
        .map_err(|e| format!("Cannot determine archive age: {e}"))
}
impl Archive {
    fn context(&self) -> (&Session, &Project) {
        match &self.item {
            ArchivedItem::Session { session, project }
            | ArchivedItem::Tab {
                session, project, ..
            } => (session, project),
        }
    }
    fn tabs(&self) -> Vec<&PluginTab> {
        match &self.item {
            ArchivedItem::Session { session, .. } => session.tabs.iter().collect(),
            ArchivedItem::Tab { tab, .. } => vec![tab],
        }
    }
}

impl SessionRegistry {
    pub fn archive_exists(&self, id: u64) -> bool {
        self.workspace
            .archives
            .iter()
            .any(|archive| archive.id == id)
    }

    pub fn archives(&self) -> ArchiveList {
        ArchiveList {
            cleanup_error: self.runtime.archive_cleanup_error.clone(),
            entries: self
                .workspace
                .archives
                .iter()
                .rev()
                .map(|archive| {
                    let (session, project) = archive.context();
                    let (kind, name) = match &archive.item {
                        ArchivedItem::Session { session, .. } => ("session", session.name.clone()),
                        ArchivedItem::Tab { tab, .. } => ("tab", tab.name.clone()),
                    };
                    ArchiveSummary {
                        id: archive.id,
                        kind,
                        name,
                        session_name: session.name.clone(),
                        project_name: project.name.clone(),
                        archived_at: archive.archived_at,
                        expires_at: archive.archived_at.saturating_add(RETENTION_SECONDS),
                        purging: archive.purging,
                        restart_terminals: archive
                            .tabs()
                            .iter()
                            .filter(|tab| {
                                self.plugins.has_runtime(&tab.kind)
                                    && tab.is_open
                                    && tab.resume_on_start
                            })
                            .count(),
                    }
                })
                .collect(),
        }
    }

    pub(super) fn capture_restart_flags(&mut self, tabs: &mut [PluginTab]) {
        for tab in tabs {
            if self.plugins.has_runtime(&tab.kind) {
                tab.resume_on_start = tab.is_open
                    && match self.runtime.terminals.get_mut(&tab.id) {
                        Some(terminal) => terminal.status().is_ok_and(|status| {
                            matches!(status, Status::Running)
                                || super::terminals::retry_codex_on_start(tab, &status)
                        }),
                        None => tab.resume_on_start,
                    };
            }
        }
    }
    pub(super) fn prepare_archive(&self, item: ArchivedItem) -> Result<Archive, String> {
        Ok(Archive {
            version: 2,
            id: self
                .workspace
                .next_archive_id
                .checked_add(1)
                .ok_or("Archive ID limit reached")?,
            archived_at: now()?,
            purging: false,
            item,
        })
    }
    pub(super) fn record_archive(&mut self, archive: Archive) {
        self.workspace.next_archive_id = archive.id;
        self.workspace.archives.push(archive);
    }

    pub fn restore_archive(&mut self, id: u64) -> Result<Snapshot, String> {
        self.ensure_not_shutting_down()?;
        let archive = self
            .workspace
            .archives
            .iter()
            .find(|archive| archive.id == id)
            .ok_or("Archive is unavailable")?
            .clone();
        if archive.purging {
            return Err("Archive deletion has started and cannot be undone".into());
        }
        if now()? >= archive.archived_at.saturating_add(RETENTION_SECONDS) {
            return Err("Archive has expired and cannot be restored".into());
        }
        let (parent, project) = archive.context();
        let parent_id = parent.id;
        if self
            .workspace
            .sessions
            .iter()
            .any(|session| session.id == parent_id)
        {
            self.ensure_session_available(parent_id)?;
        }
        if let ArchivedItem::Session { session, .. } = &archive.item {
            if self.workspace.sessions.iter().any(|existing| existing.id == session.id) {
                return Err("A session with this ID already exists".into());
            }
        } else if !self.workspace.sessions.iter().any(|session| session.id == parent_id)
            && self.workspace.archives.iter().any(|entry| matches!(&entry.item, ArchivedItem::Session { session, .. } if session.id == parent_id)) {
            return Err("Restore the archived parent session before restoring its tab".into());
        }
        if archive.tabs().iter().any(|tab| {
            self.workspace
                .sessions
                .iter()
                .flat_map(|session| &session.tabs)
                .any(|existing| existing.id == tab.id)
        }) {
            return Err("An archived tab ID is already active".into());
        }
        if !self
            .workspace
            .projects
            .iter()
            .any(|existing| existing.id == project.id)
        {
            let mut project = project.clone();
            project.display_order = self.workspace.projects.len();
            project.collapsed = false;
            self.workspace.projects.push(project);
        }
        match archive.item {
            ArchivedItem::Session { mut session, .. } => {
                session.display_order = self.workspace.sessions.len();
                self.workspace.sessions.push(session);
            }
            ArchivedItem::Tab {
                mut session,
                mut tab,
                ..
            } => {
                if !self
                    .workspace
                    .sessions
                    .iter()
                    .any(|existing| existing.id == parent_id)
                {
                    session.display_order = self.workspace.sessions.len();
                    self.workspace.sessions.push(session);
                }
                let parent = self
                    .workspace
                    .sessions
                    .iter_mut()
                    .find(|session| session.id == parent_id)
                    .unwrap();
                tab.display_order = parent.tabs.len();
                // Preserve the saved opening and restart state; no PTY is created here.
                if tab.is_open {
                    parent.activate_layout_tab(tab.id, true);
                }
                parent.tabs.push(tab);
            }
        }
        self.workspace.selected_id = Some(parent_id);
        if let Some(project_id) = self
            .workspace
            .sessions
            .iter()
            .find(|session| session.id == parent_id)
            .map(|session| session.project_id)
        {
            if let Some(project) = self
                .workspace
                .projects
                .iter_mut()
                .find(|project| project.id == project_id)
            {
                project.collapsed = false;
            }
        }
        self.workspace.archives.retain(|archive| archive.id != id);
        self.normalize_order();
        self.persist()
    }

    pub fn purge_archive(&mut self, id: u64, confirmed: bool) -> Result<Snapshot, String> {
        if !confirmed {
            return Err(
                "Explicit confirmation is required to permanently delete an archive".into(),
            );
        }
        let index = self
            .workspace
            .archives
            .iter()
            .position(|archive| archive.id == id)
            .ok_or("Archive is unavailable")?;
        if !self.workspace.archives[index].purging {
            if let ArchivedItem::Session { session, project } = &self.workspace.archives[index].item
            {
                self.run_session_hook(session, project, true)?;
            }
        }
        // Commit a non-restorable tombstone before removing artifacts. Failures
        // remain retryable across restarts, without resurrecting a partial archive.
        if !self.workspace.archives[index].purging {
            self.workspace.archives[index].purging = true;
            self.persist()?;
        }
        self.remove_archive_artifacts(&self.workspace.archives[index])?;
        self.workspace.archives.retain(|archive| archive.id != id);
        let snapshot = self.persist()?;
        if !self
            .workspace
            .archives
            .iter()
            .any(|archive| archive.purging)
        {
            self.runtime.archive_cleanup_error = None;
        }
        Ok(snapshot)
    }

    fn remove_archive_artifacts(&self, archive: &Archive) -> Result<(), String> {
        let Some(root) = &self.data_directory else {
            return Ok(());
        };
        let session_id = archive.context().0.id;
        for kind in [
            "terminal-history",
            "codex-sessions",
            "claude-sessions",
            "opencode-sessions",
        ] {
            let base = root.join(kind);
            let folder = base.join(session_id.to_string());
            for directory in [&base, &folder] {
                match std::fs::symlink_metadata(directory) {
                    Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
                    Ok(_) => {
                        return Err(format!(
                            "Refusing archive cleanup through a non-directory or symlink: {}",
                            directory.display()
                        ))
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.to_string()),
                }
            }
            let entries = match std::fs::read_dir(&folder) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.to_string()),
            };
            let tabs = archive.tabs();
            for entry in entries {
                let entry = entry.map_err(|e| e.to_string())?;
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                let owned = tabs.iter().any(|tab| {
                    let id = tab.id;
                    if kind == "terminal-history" {
                        name == format!("{id}.txt") || name == format!("{id}.tmp")
                    } else {
                        name == format!("{id}.json")
                            || name == format!("{id}.lock")
                            || (name.starts_with(&format!("{id}.")) && name.ends_with(".tmp"))
                    }
                });
                if owned {
                    match std::fs::remove_file(entry.path()) {
                        Ok(()) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => {
                            return Err(format!("Cannot purge {}: {error}", entry.path().display()))
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub fn purge_expired_archives(&mut self, timestamp: u64) -> Result<usize, String> {
        let ids: Vec<_> = self
            .workspace
            .archives
            .iter()
            .filter(|archive| {
                archive.purging
                    || timestamp >= archive.archived_at.saturating_add(RETENTION_SECONDS)
            })
            .map(|archive| archive.id)
            .collect();
        let mut count = 0;
        let mut failures = Vec::new();
        for id in ids {
            match self.purge_archive(id, true) {
                Ok(_) => count += 1,
                Err(error) => failures.push(format!("Archive {id}: {error}")),
            }
        }
        if failures.is_empty() {
            self.runtime.archive_cleanup_error = None;
            Ok(count)
        } else {
            let error = failures.join("; ");
            self.runtime.archive_cleanup_error = Some(error.clone());
            Err(error)
        }
    }
    pub(super) fn run_archive_maintenance(&mut self) {
        if let Err(error) = now().and_then(|timestamp| self.purge_expired_archives(timestamp)) {
            self.runtime.archive_cleanup_error = Some(error);
        }
    }
}

#[cfg(test)]
#[path = "archives_tests.rs"]
mod tests;

impl Archive {
    /// Decode schema-one archives without changing IDs, selection or opaque data.
    pub fn upgrade_plugin_data(&mut self) {
        let session = match &mut self.item {
            ArchivedItem::Session { session, .. } | ArchivedItem::Tab { session, .. } => session,
        };
        if self.version == 1 {
            if let Some(association) = &session.pull_request {
                session
                    .plugin_data
                    .entry("pull-request".into())
                    .or_insert_with(|| super::Namespace {
                        version: 1,
                        revision: 1,
                        value: serde_json::to_value(association).expect("association"),
                    });
            }
        }
        session.pull_request = session
            .plugin_data
            .get("pull-request")
            .and_then(|n| serde_json::from_value(n.value.clone()).ok());
        self.version = 2;
    }
}
