use crate::storage::{Metadata, MetadataStore, MetadataUpdate};
use crate::terminal_session::TerminalSession;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub mod archives;
pub mod cleanup;
pub type PluginData = std::collections::BTreeMap<String, Namespace>;
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Namespace {
    pub version: u32,
    pub revision: u64,
    pub value: serde_json::Value,
}

mod history;
mod layout;
mod projects;
mod tabs;
#[path = "core/pty/lifecycle.rs"]
mod terminals;
pub use projects::Project;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<SessionTag>,
    #[serde(default)]
    pub plugin_data: PluginData,
    pub pull_request: Option<crate::core::pull_request_compat::Association>,
    pub project_id: u64,
    pub id: u64,
    pub name: String,
    pub base_directory: String,
    pub display_order: usize,
    pub tabs: Vec<PluginTab>,
    pub selected_tab_id: Option<u64>,
}

pub use crate::core::pty::TabConfig;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginTab {
    #[serde(
        default,
        skip_deserializing,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub runtime_present: bool,
    #[serde(default, skip_deserializing)]
    pub notifications: std::collections::BTreeMap<String, u32>,
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub codex_activity: Option<crate::codex::Activity>,
    #[serde(default)]
    pub plugin_data: PluginData,
    pub config_version: u32,
    pub kind: String,
    pub is_open: bool,
    pub resume_on_start: bool,
    pub id: u64,
    pub name: String,
    pub display_order: usize,
    pub config: serde_json::Value,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub projects: Vec<Project>,
    pub sessions: Vec<Session>,
    pub selected_id: Option<u64>,
}

// Durable definitions are separate from open tabs and native PTY resources.
pub struct SessionRegistry {
    pub(crate) system: crate::system::SystemServices,
    data_directory: Option<std::path::PathBuf>,
    pub(crate) actions_directory: Option<std::path::PathBuf>,
    projects: Vec<Project>,
    next_project_id: u64,
    sessions: Vec<Session>,
    store: Option<MetadataStore>,
    last_saved: Option<Metadata>,
    archives: Vec<archives::Archive>,
    next_archive_id: u64,
    archive_cleanup_error: Option<String>,
    selected_id: Option<u64>,
    next_id: u64,
    next_terminal_id: u64,
    next_tab_id: u64,
    // Keyed by tab ID, never by navigation selection or session position.
    pub terminals: HashMap<u64, TerminalSession>,
    codex_activity: HashMap<u64, crate::codex::Activity>,
    tab_notifications: HashMap<u64, std::collections::BTreeMap<String, u32>>,
    focused_tabs: std::collections::HashSet<u64>,
    completed_turns: HashMap<u64, (String, u64)>,
    pub file_watches: HashMap<u64, crate::core::fs::watch::Watch>,
    pub interactions: crate::core::interactions::Broker,
    pub sdk_attachments: HashMap<u64, String>,
    pub http_jobs: HashMap<(u64, String), std::sync::Arc<crate::plugins::Job>>,
    pub plugin_jobs: HashMap<u64, std::sync::Arc<crate::plugins::Job>>,
    cleanup_reservations: HashMap<u64, std::sync::Arc<()>>,
    shutdown_reservation: Option<std::sync::Arc<()>>,
    session_cleanup_reservations: HashMap<u64, std::sync::Arc<()>>,
    shutdown_complete: bool,
}

impl SessionRegistry {
    pub fn set_actions_directory(&mut self, directory: std::path::PathBuf) {
        self.actions_directory = Some(directory);
        self.run_archive_maintenance();
    }

    #[cfg(test)]
    pub fn open(directory: &std::path::Path) -> Result<Self, String> {
        let mut registry = Self::open_with(directory, crate::system::services())?;
        registry.run_archive_maintenance();
        Ok(registry)
    }
    pub fn open_with(
        directory: &std::path::Path,
        system: crate::system::SystemServices,
    ) -> Result<Self, String> {
        let store = MetadataStore::open_with(directory, system.files.as_ref())?;
        let metadata = store.load()?;
        let registry = Self {
            system,
            data_directory: Some(directory.to_path_buf()),
            projects: metadata.snapshot.projects.clone(),
            next_project_id: metadata.project_sequence,
            sessions: metadata.snapshot.sessions.clone(),
            selected_id: metadata.snapshot.selected_id,
            next_id: metadata.session_sequence,
            next_tab_id: metadata.tab_sequence,
            store: Some(store),
            archives: metadata.archives.clone(),
            next_archive_id: metadata.archive_sequence,
            archive_cleanup_error: None,
            last_saved: Some(metadata),
            actions_directory: None,
            next_terminal_id: 0,
            terminals: HashMap::new(),
            codex_activity: HashMap::new(),
            tab_notifications: Default::default(),
            focused_tabs: Default::default(),
            completed_turns: Default::default(),
            interactions: Default::default(),
            sdk_attachments: HashMap::new(),
            file_watches: HashMap::new(),
            plugin_jobs: HashMap::new(),
            http_jobs: HashMap::new(),
            cleanup_reservations: Default::default(),
            shutdown_reservation: None,
            session_cleanup_reservations: Default::default(),
            shutdown_complete: false,
        };
        Ok(registry)
    }

    fn persist(&mut self) -> Result<Snapshot, String> {
        for session in &mut self.sessions {
            session.normalize_layout();
        }
        let metadata = Metadata {
            snapshot: self.snapshot(),
            archives: self.archives.clone(),
            archive_sequence: self.next_archive_id,
            project_sequence: self.next_project_id,
            session_sequence: self.next_id,
            tab_sequence: self.next_tab_id,
        };
        if let Some(store) = &mut self.store {
            if let Err(error) = store.save(&metadata) {
                if let Some(previous) = &self.last_saved {
                    self.projects = previous.snapshot.projects.clone();
                    self.next_project_id = previous.project_sequence;
                    self.sessions = previous.snapshot.sessions.clone();
                    self.selected_id = previous.snapshot.selected_id;
                    self.next_id = previous.session_sequence;
                    self.next_tab_id = previous.tab_sequence;
                    self.archives = previous.archives.clone();
                    self.next_archive_id = previous.archive_sequence;
                }
                return Err(error);
            }
            self.last_saved = Some(metadata);
        }
        Ok(self.snapshot())
    }

    fn persist_update(&mut self, update: MetadataUpdate) -> Result<Snapshot, String> {
        self.commit_metadata_update(update)?;
        Ok(self.snapshot())
    }

    fn commit_metadata_update(&mut self, update: MetadataUpdate) -> Result<(), String> {
        if let Some(store) = &mut self.store {
            store.update(&update)?;
        }
        // Failed writes leave memory untouched. Successful writes must also
        // survive a later full-snapshot rollback without cloning all metadata.
        update.apply(
            &mut self.projects,
            &mut self.sessions,
            &mut self.selected_id,
        );
        if let Some(saved) = &mut self.last_saved {
            update.apply(
                &mut saved.snapshot.projects,
                &mut saved.snapshot.sessions,
                &mut saved.snapshot.selected_id,
            );
        }
        Ok(())
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            projects: self.projects.clone(),
            sessions: self
                .sessions
                .iter()
                .cloned()
                .map(|mut session| {
                    session.tags = session.visible_tags();
                    for tab in &mut session.tabs {
                        tab.notifications = self
                            .tab_notifications
                            .get(&tab.id)
                            .filter(|_| tab.is_open)
                            .cloned()
                            .unwrap_or_default();
                        tab.runtime_present = self.terminals.contains_key(&tab.id);
                        tab.codex_activity = self.codex_activity.get(&tab.id).map(|activity| {
                            if !tab.resume_on_start {
                                crate::codex::Activity::Stopped
                            } else {
                                *activity
                            }
                        });
                    }
                    session
                        .tags
                        .retain(|tag| !tag.name.eq_ignore_ascii_case("Codex"));
                    if let Some(tag) = codex_summary(&session.tabs) {
                        session.tags.push(tag);
                        session.tags.sort_by(|a, b| b.priority.cmp(&a.priority));
                    }
                    session
                })
                .collect(),
            selected_id: self.selected_id,
        }
    }

    pub fn create_from_first_action(
        &mut self,
        project_id: Option<u64>,
        name: String,
        directory: String,
        config_directory: &std::path::Path,
        description: String,
    ) -> Result<Snapshot, String> {
        let group = project_id
            .or_else(|| self.projects.first().map(|g| g.id))
            .ok_or("Create a project first")?;
        self.project(group)?;
        // Validate the YAML before changing metadata. Each opening owns its copy.
        let action = crate::actions::load_project_with(&self.system, config_directory, group)?
            .into_iter()
            .find(|action| crate::plugins::has_runtime(&action.kind))
            .ok_or("Project needs a terminal action to initialize a session")?;
        crate::plugins::validate(&action.kind, action.config_version, &action.config)?;
        self.insert_session(group, name, directory, Some(action), description)
    }

    // Legacy stopped fixtures for restoration and explicit-start integration tests.
    #[cfg(test)]
    pub fn create(&mut self, name: String, directory: String) -> Result<Snapshot, String> {
        valid_name(name.clone())?;
        validate_directory(&directory)?;
        if self.projects.is_empty() {
            self.create_project("Default".into(), directory.clone())?;
        }
        self.create_in_project(self.projects[0].id, name, directory)
    }

    #[cfg(test)]
    pub fn create_in_project(
        &mut self,
        project_id: u64,
        name: String,
        directory: String,
    ) -> Result<Snapshot, String> {
        self.insert_session(project_id, name, directory, None, String::new())
    }

    fn insert_session(
        &mut self,
        project_id: u64,
        name: String,
        directory: String,
        initial_action: Option<crate::actions::Action>,
        description: String,
    ) -> Result<Snapshot, String> {
        self.ensure_not_shutting_down()?;
        let name = valid_name(name)?;
        let root = self.project(project_id)?.root_directory.clone();
        let directory = if directory.trim().is_empty() {
            root
        } else {
            directory
        };
        validate_directory(&directory)?;
        self.next_id += 1;
        self.sessions.push(Session {
            description,
            tags: vec![],
            plugin_data: Default::default(),
            pull_request: None,
            project_id,
            id: self.next_id,
            name,
            base_directory: directory,
            display_order: self.sessions.len(),
            tabs: vec![],
            selected_tab_id: None,
        });
        self.projects
            .iter_mut()
            .find(|g| g.id == project_id)
            .unwrap()
            .collapsed = false;
        self.selected_id = Some(self.next_id);
        if let Some(action) = initial_action {
            self.create_plugin_tab(
                self.next_id,
                action.name,
                action.kind,
                action.config_version,
                action.config,
            )
        } else {
            self.insert_tab(self.next_id, None)
        }
    }

    pub fn update_in_project(
        &mut self,
        id: u64,
        project_id: u64,
        name: String,
        directory: String,
    ) -> Result<Snapshot, String> {
        self.update_details(id, project_id, name, directory, None)
    }

    pub fn update_details(
        &mut self,
        id: u64,
        project_id: u64,
        name: String,
        directory: String,
        description: Option<String>,
    ) -> Result<Snapshot, String> {
        self.ensure_session_available(id)?;
        self.project(project_id)?;
        let name = valid_name(name)?;
        let session = self
            .sessions
            .iter()
            .find(|w| w.id == id)
            .ok_or("Session is unavailable")?;
        if session.base_directory != directory {
            validate_directory(&directory)?;
        }
        let description = description.unwrap_or_else(|| session.description.clone());
        if session.name == name
            && session.base_directory == directory
            && session.project_id == project_id
            && session.description == description
        {
            return Ok(self.snapshot());
        }
        self.persist_update(MetadataUpdate::SessionDetails {
            id,
            name,
            directory,
            project_id,
            description,
        })
    }

    pub fn update(&mut self, id: u64, name: String, directory: String) -> Result<Snapshot, String> {
        let group = self.session_project(id)?;
        self.update_in_project(id, group, name, directory)
    }

    pub fn select(&mut self, id: u64) -> Result<Snapshot, String> {
        if !self.sessions.iter().any(|w| w.id == id) {
            return Err("Session is unavailable".into());
        }
        if self.selected_id == Some(id) {
            return Ok(self.snapshot());
        }
        self.persist_update(MetadataUpdate::SelectedSession(id))
    }

    pub fn reorder(&mut self, id: u64, position: usize) -> Result<Snapshot, String> {
        if position >= self.sessions.len() {
            return Err("Invalid session position".into());
        }
        let index = self
            .sessions
            .iter()
            .position(|w| w.id == id)
            .ok_or("Session is unavailable")?;
        let session = self.sessions.remove(index);
        self.sessions.insert(position, session);
        self.normalize_order();
        self.persist()
    }

    #[cfg(test)]
    pub fn close(&mut self, id: u64, confirmed: bool) -> Result<Snapshot, String> {
        let (item, _) = self.prepare_session_closure(id, confirmed)?;
        let archives::ArchivedItem::Session { session, project } = &item else {
            unreachable!()
        };
        self.run_session_hook(session, project, false)?;
        self.finish_session_closure(id, confirmed, item)
    }

    pub(super) fn prepare_session_closure(
        &mut self,
        id: u64,
        confirmed: bool,
    ) -> Result<(archives::ArchivedItem, Vec<u64>), String> {
        self.ensure_session_available(id)?;
        self.run_archive_maintenance();
        let mut session = self.sessions.iter().find(|s| s.id == id).unwrap().clone();
        self.capture_restart_flags(&mut session.tabs);
        let project = self.project(session.project_id)?.clone();
        let tabs = session.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>();
        self.prepare_terminal_closure(&tabs, confirmed)?;
        Ok((archives::ArchivedItem::Session { session, project }, tabs))
    }

    pub(super) fn finish_session_closure(
        &mut self,
        id: u64,
        confirmed: bool,
        item: archives::ArchivedItem,
    ) -> Result<Snapshot, String> {
        self.ensure_session_available(id)?;
        let archive = self.prepare_archive(item)?;
        let index = self
            .sessions
            .iter()
            .position(|session| session.id == id)
            .unwrap();
        let plugin_tabs: Vec<_> = self.sessions[index].tabs.iter().map(|t| t.id).collect();
        self.cancel_plugin_jobs(&plugin_tabs)?;
        let terminal_ids: Vec<_> = plugin_tabs
            .iter()
            .filter_map(|tab| self.terminals.get(tab).map(|terminal| terminal.id))
            .collect();
        for terminal in terminal_ids {
            self.terminate_session(terminal, confirmed)?;
        }
        for tab in &plugin_tabs {
            self.file_watches.remove(tab);
            self.interactions.detach(*tab);
            self.sdk_attachments.remove(tab);
        }
        self.sessions.remove(index);
        self.record_archive(archive);
        self.normalize_order();
        if self.selected_id == Some(id) {
            self.selected_id = self
                .sessions
                .get(index.min(self.sessions.len().saturating_sub(1)))
                .map(|session| session.id);
        }
        self.persist()
    }

    fn normalize_order(&mut self) {
        for (order, session) in self.sessions.iter_mut().enumerate() {
            session.display_order = order;
        }
    }

    fn tab_session_mut(&mut self, tab_id: u64) -> Result<&mut Session, String> {
        self.ensure_tab_available(tab_id)?;
        self.sessions
            .iter_mut()
            .find(|w| w.tabs.iter().any(|t| t.id == tab_id))
            .ok_or("Tab is unavailable".into())
    }

    /// Borrow the owner for SDK authorization without cloning a workspace snapshot.
    pub(crate) fn tab_session(&self, tab_id: u64) -> Result<&Session, String> {
        self.ensure_tab_available(tab_id)?;
        self.sessions
            .iter()
            .find(|session| session.tabs.iter().any(|tab| tab.id == tab_id))
            .ok_or("Tab is unavailable".into())
    }
}

fn valid_name(name: String) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Session name is required".into());
    }
    Ok(name.into())
}

fn validate_directory(directory: &str) -> Result<(), String> {
    let path = std::path::Path::new(directory);
    if !path.is_absolute() || !path.is_dir() {
        return Err("Base directory must be an absolute path to an existing directory".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
impl PluginTab {
    pub fn terminal_config(&self) -> TabConfig {
        serde_json::from_value(self.config.clone()).unwrap()
    }
}

impl SessionRegistry {
    #[cfg(test)]
    pub fn associate_pull_request(
        &mut self,
        tab_id: u64,
        association: Option<crate::core::pull_request_compat::Association>,
    ) -> Result<Snapshot, String> {
        self.open_plugin_tab(tab_id)?;
        let session_id = self.tab_session_mut(tab_id)?.id;
        self.associate_session_pull_request(session_id, association)
    }
    pub fn associate_session_pull_request(
        &mut self,
        session_id: u64,
        association: Option<crate::core::pull_request_compat::Association>,
    ) -> Result<Snapshot, String> {
        if let Some(association) = &association {
            association.validate()?;
        }
        let tabs: Vec<_> = self
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .ok_or("Session is unavailable")?
            .tabs
            .iter()
            .map(|t| t.id)
            .collect();
        self.cancel_plugin_jobs(&tabs)?;
        let data = &mut self
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
            .unwrap()
            .plugin_data;
        let revision = data.get("pull-request").map_or(0, |n| n.revision);
        self.replace_plugin_data(
            session_id,
            None,
            "pull-request",
            revision,
            1,
            serde_json::to_value(association).map_err(|e| e.to_string())?,
        )?;
        Ok(self.snapshot())
    }
    pub fn prepare_plugin_attachment(&mut self, tab: u64) -> Result<(), String> {
        self.cancel_plugin_jobs(&[tab])?;
        self.interactions.begin_attach(tab);
        self.file_watches.remove(&tab);
        Ok(())
    }
    pub fn cancel_plugin_work(&mut self, tab: u64) -> Result<(), String> {
        self.cancel_plugin_jobs(&[tab])?;
        self.interactions.detach(tab);
        self.file_watches.remove(&tab);
        Ok(())
    }
    pub fn cancel_plugin_jobs(&mut self, tabs: &[u64]) -> Result<(), String> {
        use std::sync::atomic::Ordering;
        let jobs = self.jobs_for_tabs(tabs);
        for job in &jobs {
            job.cancel.store(true, Ordering::Release);
        }
        // Shared callers wait through cleanup::run, outside the registry lock.
        if jobs.iter().any(|job| !job.finished.load(Ordering::Acquire)) {
            return Err("busy: Plugin cleanup is still running".into());
        }
        self.http_jobs.retain(|(id, _), _| !tabs.contains(id));
        for id in tabs {
            self.plugin_jobs.remove(id);
        }
        Ok(())
    }
}
impl Drop for SessionRegistry {
    fn drop(&mut self) {
        for cancel in self.plugin_jobs.values().chain(self.http_jobs.values()) {
            cancel
                .cancel
                .store(true, std::sync::atomic::Ordering::Release);
        }
    }
}

impl SessionRegistry {
    /// Validate a session namespace before cancelling the plugin's current work.
    pub(crate) fn validate_session_replacement(
        &self,
        session_id: u64,
        plugin: &str,
        expected: u64,
        version: u32,
        value: &serde_json::Value,
    ) -> Result<(), String> {
        self.ensure_session_available(session_id)?;
        let data = &self
            .sessions
            .iter()
            .find(|session| session.id == session_id)
            .ok_or("Session unavailable")?
            .plugin_data;
        prepare_namespace_replacement(data, plugin, expected, version, value.clone())?;
        Ok(())
    }

    pub fn read_plugin_data(
        &self,
        session_id: u64,
        tab_id: Option<u64>,
        namespace: &str,
    ) -> Result<Option<&Namespace>, String> {
        let session = self
            .sessions
            .iter()
            .find(|session| session.id == session_id)
            .ok_or("Session unavailable")?;
        let data = if let Some(id) = tab_id {
            &session
                .tabs
                .iter()
                .find(|tab| tab.id == id)
                .ok_or("Tab unavailable")?
                .plugin_data
        } else {
            &session.plugin_data
        };
        Ok(data.get(namespace))
    }

    pub fn replace_plugin_data(
        &mut self,
        session_id: u64,
        tab_id: Option<u64>,
        plugin: &str,
        expected: u64,
        version: u32,
        value: serde_json::Value,
    ) -> Result<Namespace, String> {
        self.ensure_session_available(session_id)?;
        if version == 0 {
            return Err("Invalid namespace version".into());
        }
        let session = self
            .sessions
            .iter()
            .find(|session| session.id == session_id)
            .ok_or("Session is unavailable")?;
        let data = if let Some(id) = tab_id {
            &session
                .tabs
                .iter()
                .find(|tab| tab.id == id && tab.is_open)
                .ok_or("Open tab is unavailable")?
                .plugin_data
        } else {
            &session.plugin_data
        };
        let (namespace, replacement) =
            prepare_namespace_replacement(data, plugin, expected, version, value)?;
        let update = if let Some(id) = tab_id {
            MetadataUpdate::TabData {
                id,
                plugin_data: replacement,
            }
        } else {
            let pull_request = replacement
                .get("pull-request")
                .and_then(|namespace| serde_json::from_value(namespace.value.clone()).ok());
            MetadataUpdate::SessionData {
                id: session_id,
                plugin_data: replacement,
                pull_request,
            }
        };
        // Namespace callers only need the committed revision, not a cloned
        // snapshot of every session and tab for each autosave.
        self.commit_metadata_update(update)?;
        Ok(namespace)
    }
}

/// Validate a proposed owner payload without mutating live state or revisions.
fn prepare_namespace_replacement(
    data: &PluginData,
    plugin: &str,
    expected: u64,
    version: u32,
    value: serde_json::Value,
) -> Result<(Namespace, PluginData), String> {
    if version == 0 {
        return Err("Invalid namespace version".into());
    }
    if data.get(plugin).map_or(0, |namespace| namespace.revision) != expected {
        return Err("revision_conflict: Plugin data changed; reload before saving".into());
    }
    let namespace = Namespace {
        version,
        revision: expected.checked_add(1).ok_or("Revision overflow")?,
        value,
    };
    let mut replacement = data.clone();
    replacement.insert(plugin.into(), namespace.clone());
    if serde_json::to_vec(&replacement)
        .map_err(|error| error.to_string())?
        .len()
        > 65_536
    {
        return Err("Plugin data exceeds owner's 64 KiB limit".into());
    }
    Ok((namespace, replacement))
}

/// Host-owned metadata, stored alongside namespaces for archive compatibility.
const TAG_NAMESPACE: &str = "ongleet.session-tags";
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SessionTag {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub indicators: Vec<TagIndicator>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(default, alias = "color", skip_serializing_if = "Option::is_none")]
    pub dot: Option<String>,
    #[serde(default)]
    pub priority: i32,
}
/// A counted status group; member names provide accessible hover details.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct TagIndicator {
    pub label: String,
    pub color: String,
    pub count: usize,
    pub members: Vec<String>,
}

fn codex_summary(tabs: &[PluginTab]) -> Option<SessionTag> {
    use crate::codex::Activity;
    let indicators: Vec<_> = [
        (Activity::Question, "Question", "#f59e0b"),
        (Activity::Starting, "Starting", "#f59e0b"),
        (Activity::Approval, "Awaiting approval", "#f59e0b"),
        (Activity::Working, "Working", "#60a5fa"),
        (Activity::Idle, "Idle", "#22c55e"),
        (Activity::Stopped, "Stopped", "#94a3b8"),
    ]
    .into_iter()
    .filter_map(|(state, label, color)| {
        let members: Vec<_> = tabs
            .iter()
            .filter(|tab| tab.is_open && tab.codex_activity == Some(state))
            .map(|tab| tab.name.clone())
            .collect();
        (!members.is_empty()).then(|| TagIndicator {
            label: label.into(),
            color: color.into(),
            count: members.len(),
            members,
        })
    })
    .collect();
    (!indicators.is_empty()).then(|| SessionTag {
        name: "Codex".into(),
        background: None,
        dot: None,
        priority: 100,
        indicators,
    })
}

const TAB_TAG_NAMESPACE: &str = "ongleet.tab-tags";
#[derive(Clone, Deserialize, Serialize, PartialEq)]
struct OwnedTag {
    key: String,
    tag: SessionTag,
}
impl PluginTab {
    fn owned_tags(&self) -> Vec<OwnedTag> {
        self.plugin_data
            .get(TAB_TAG_NAMESPACE)
            .and_then(|n| serde_json::from_value(n.value.clone()).ok())
            .unwrap_or_default()
    }
}
impl Session {
    fn visible_tags(&self) -> Vec<SessionTag> {
        let mut tags = self.session_tags();
        for tab in self.tabs.iter().filter(|tab| tab.is_open) {
            tags.extend(tab.owned_tags().into_iter().map(|entry| entry.tag));
        }
        tags.sort_by(|a, b| b.priority.cmp(&a.priority));
        tags
    }
    pub fn session_tags(&self) -> Vec<SessionTag> {
        let mut tags: Vec<SessionTag> = self
            .plugin_data
            .get(TAG_NAMESPACE)
            .and_then(|n| serde_json::from_value(n.value.clone()).ok())
            .unwrap_or_default();
        tags.sort_by(|a, b| b.priority.cmp(&a.priority));
        tags
    }
}
impl SessionRegistry {
    pub fn add_session_tag(&mut self, id: u64, tag: SessionTag) -> Result<Snapshot, String> {
        let mut tags = self
            .sessions
            .iter()
            .find(|s| s.id == id)
            .ok_or("Session is unavailable")?
            .session_tags();
        if let Some(existing) = tags
            .iter_mut()
            .find(|t| t.name.to_lowercase() == tag.name.trim().to_lowercase())
        {
            *existing = tag;
        } else {
            tags.push(tag);
        }
        self.set_session_tags(id, tags)
    }

    pub fn remove_session_tag(&mut self, id: u64, name: String) -> Result<Snapshot, String> {
        let mut tags = self
            .sessions
            .iter()
            .find(|s| s.id == id)
            .ok_or("Session is unavailable")?
            .session_tags();
        let name = name.trim().to_lowercase();
        if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
            return Err("Tag names must contain 1–40 characters without controls".into());
        }
        tags.retain(|t| t.name.to_lowercase() != name);
        self.set_session_tags(id, tags)
    }

    fn set_session_tags(&mut self, id: u64, mut tags: Vec<SessionTag>) -> Result<Snapshot, String> {
        validate_tags(&mut tags)?;
        let session = self
            .sessions
            .iter()
            .find(|s| s.id == id)
            .ok_or("Session is unavailable")?;
        if session.session_tags() == tags {
            return Ok(self.snapshot());
        }
        let revision = session
            .plugin_data
            .get(TAG_NAMESPACE)
            .map_or(0, |n| n.revision);
        self.replace_plugin_data(
            id,
            None,
            TAG_NAMESPACE,
            revision,
            1,
            serde_json::to_value(tags).map_err(|e| e.to_string())?,
        )?;
        Ok(self.snapshot())
    }
}

fn validate_tags(tags: &mut [SessionTag]) -> Result<(), String> {
    if tags.len() > 16 {
        return Err("At most 16 session tags are allowed".into());
    }
    let mut names = std::collections::HashSet::new();
    for tag in tags.iter_mut() {
        tag.name = tag.name.trim().to_string();
        if tag.name.is_empty()
            || tag.name.chars().count() > 40
            || tag.name.chars().any(char::is_control)
        {
            return Err("Tag names must contain 1–40 characters without controls".into());
        }
        if !names.insert(tag.name.to_lowercase()) {
            return Err("Duplicate tag name".into());
        }
        if tag.indicators.len() > 16 {
            return Err("At most 16 tag indicators are allowed".into());
        }
        for indicator in &tag.indicators {
            if indicator.label.is_empty()
                || indicator.label.chars().count() > 80
                || indicator.label.chars().any(char::is_control)
                || indicator.count == 0
                || indicator.members.len() > 64
                || indicator.members.iter().any(|member| member.len() > 1024)
            {
                return Err("Invalid tag indicator".into());
            }
            if indicator.color.len() != 7
                || !indicator.color.starts_with('#')
                || !indicator.color[1..].bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("Tag indicator colors must use #RRGGBB".into());
            }
        }
        for color in [&mut tag.background, &mut tag.dot].into_iter().flatten() {
            if color.len() != 7
                || !color.starts_with('#')
                || !color[1..].bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("Tag colors must use #RRGGBB".into());
            }
            color.make_ascii_lowercase();
        }
    }
    tags.sort_by(|a, b| b.priority.cmp(&a.priority));
    Ok(())
}

impl SessionRegistry {
    pub fn set_tab_tag(
        &mut self,
        id: u64,
        key: String,
        tag: Option<SessionTag>,
    ) -> Result<Snapshot, String> {
        if key.is_empty() || key.len() > 128 || key.chars().any(char::is_control) {
            return Err("Tag keys must contain 1–128 bytes without controls".into());
        }
        self.open_plugin_tab(id)?;
        let session = self
            .sessions
            .iter()
            .find(|s| s.tabs.iter().any(|t| t.id == id))
            .ok_or("Tab unavailable")?;
        let tab = session.tabs.iter().find(|t| t.id == id).unwrap();
        let previous = tab.owned_tags();
        let mut entries = previous.clone();
        if let Some(mut tag) = tag {
            validate_tags(std::slice::from_mut(&mut tag))?;
            if let Some(entry) = entries.iter_mut().find(|entry| entry.key == key) {
                entry.tag = tag;
            } else {
                entries.push(OwnedTag { key, tag });
            }
        } else {
            entries.retain(|entry| entry.key != key);
        }
        if entries == previous {
            return Ok(self.snapshot());
        }
        if entries.len() > 16 {
            return Err("At most 16 tags per tab are allowed".into());
        }
        let revision = tab
            .plugin_data
            .get(TAB_TAG_NAMESPACE)
            .map_or(0, |n| n.revision);
        let session_id = session.id;
        self.replace_plugin_data(
            session_id,
            Some(id),
            TAB_TAG_NAMESPACE,
            revision,
            1,
            serde_json::to_value(entries).map_err(|e| e.to_string())?,
        )?;
        Ok(self.snapshot())
    }
}

impl SessionRegistry {
    pub fn set_tab_notification(&mut self, id: u64, key: String, count: u32) -> Result<(), String> {
        self.open_plugin_tab(id)?;
        if key.is_empty() || key.len() > 80 || key.chars().any(char::is_control) {
            return Err("Invalid notification key".into());
        }
        let entries = self.tab_notifications.entry(id).or_default();
        if count == 0 || self.focused_tabs.contains(&id) {
            entries.remove(&key);
        } else {
            if !entries.contains_key(&key) && entries.len() >= 16 {
                return Err("At most 16 notification keys per tab are allowed".into());
            }
            entries.insert(key, count);
        }
        Ok(())
    }

    pub fn set_tab_notification_focus(&mut self, id: u64, focused: bool) -> Result<bool, String> {
        self.open_plugin_tab(id)?;
        if focused {
            let changed = self.focused_tabs.insert(id);
            let cleared = self.tab_notifications.remove(&id).is_some();
            Ok(changed || cleared)
        } else {
            Ok(self.focused_tabs.remove(&id))
        }
    }

    pub fn is_codex_tab(&self, tab_id: u64) -> Result<bool, String> {
        let tab = self.runtime_tab(tab_id)?;
        let wrapper = tab
            .config
            .get("executable")
            .and_then(|value| value.as_str())
            .and_then(|value| std::path::Path::new(value).file_name())
            .is_some_and(|name| name == "ong-codex" || name == "ong-codex.exe");
        Ok(wrapper || self.codex_activity.contains_key(&tab_id))
    }

    pub fn ensure_agent_input_ready(&self, tab_id: u64) -> Result<(), String> {
        if matches!(
            self.codex_activity.get(&tab_id),
            Some(crate::codex::Activity::Starting | crate::codex::Activity::Stopped)
        ) || (self.is_codex_tab(tab_id)? && !self.codex_activity.contains_key(&tab_id))
        {
            return Err("Codex input is unavailable. Wait for startup and complete directory trust or other setup prompts in this tab, then retry. No input was written.".into());
        }
        Ok(())
    }

    pub fn codex_input_ready(&mut self, tab_id: u64, launch: &str) -> Result<(), String> {
        let session_id = self
            .sessions
            .iter()
            .find(|session| session.tabs.iter().any(|tab| tab.id == tab_id))
            .ok_or("Session is unavailable")?
            .id;
        let data = self
            .data_directory
            .as_ref()
            .ok_or("Application data is unavailable")?;
        crate::codex::mark_input_ready(&self.system, data, session_id, tab_id, launch)?;
        self.update_codex_activity(session_id, tab_id, launch)
    }

    pub fn update_codex_activity(
        &mut self,
        session_id: u64,
        tab_id: u64,
        launch: &str,
    ) -> Result<(), String> {
        if launch.len() != 32 || !launch.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Invalid Codex launch token".into());
        }
        let session = self
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .ok_or("Session is unavailable")?;
        if !session.tabs.iter().any(|t| t.id == tab_id && t.is_open)
            || !self.terminals.contains_key(&tab_id)
        {
            return Err("Terminal tab is unavailable".into());
        }
        let data = self
            .data_directory
            .as_ref()
            .ok_or("Application data is unavailable")?;
        if let Some(activity) = crate::codex::activity_for_launch(data, session_id, tab_id, launch)?
        {
            self.codex_activity.insert(tab_id, activity);
            if let Some(count) =
                crate::codex::completed_turns_for_launch(data, session_id, tab_id, launch)?
            {
                let previous = self
                    .completed_turns
                    .insert(tab_id, (launch.to_string(), count));
                let old = previous
                    .filter(|(token, _)| token == launch)
                    .map(|(_, count)| count)
                    .unwrap_or(0);
                if count > old && !self.focused_tabs.contains(&tab_id) {
                    let notifications = self.tab_notifications.entry(tab_id).or_default();
                    let unread = notifications.entry("agent-response".into()).or_default();
                    *unread = unread.saturating_add((count - old).min(u32::MAX as u64) as u32);
                }
            }
        }
        Ok(())
    }
}

impl SessionRegistry {
    pub fn tags_for_tab(&self, id: u64) -> Result<Vec<SessionTag>, String> {
        self.sessions
            .iter()
            .find(|s| s.tabs.iter().any(|t| t.id == id))
            .map(Session::session_tags)
            .ok_or("Tab is unavailable".into())
    }
}

#[cfg(test)]
impl Default for SessionRegistry {
    fn default() -> Self {
        Self {
            system: crate::system::services(),
            data_directory: Default::default(),
            actions_directory: Default::default(),
            projects: Default::default(),
            next_project_id: Default::default(),
            sessions: Default::default(),
            store: Default::default(),
            last_saved: Default::default(),
            archives: Default::default(),
            next_archive_id: Default::default(),
            archive_cleanup_error: Default::default(),
            selected_id: Default::default(),
            next_id: Default::default(),
            next_terminal_id: Default::default(),
            next_tab_id: Default::default(),
            terminals: Default::default(),
            codex_activity: Default::default(),
            tab_notifications: Default::default(),
            focused_tabs: Default::default(),
            completed_turns: Default::default(),
            file_watches: Default::default(),
            interactions: Default::default(),
            sdk_attachments: Default::default(),
            http_jobs: Default::default(),
            plugin_jobs: Default::default(),
            cleanup_reservations: Default::default(),
            shutdown_reservation: None,
            session_cleanup_reservations: Default::default(),
            shutdown_complete: false,
        }
    }
}
