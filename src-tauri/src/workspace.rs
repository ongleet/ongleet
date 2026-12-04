//! Durable workspace state and its SQLite commit/rollback boundary.
//! No PTYs, attachments, jobs, watches or runtime services belong here.
use crate::{
    session::{archives::Archive, Project, Session, Snapshot},
    storage::{Metadata, MetadataStore, MetadataUpdate},
};

#[derive(Default)]
pub(crate) struct WorkspaceState {
    pub(crate) projects: Vec<Project>,
    pub(crate) next_project_id: u64,
    pub(crate) sessions: Vec<Session>,
    pub(crate) archives: Vec<Archive>,
    pub(crate) next_archive_id: u64,
    pub(crate) selected_id: Option<u64>,
    pub(crate) next_id: u64,
    pub(crate) next_tab_id: u64,
}
impl WorkspaceState {
    pub(crate) fn snapshot(&self) -> Snapshot {
        let mut snapshot = Snapshot {
            projects: self.projects.clone(),
            sessions: self.sessions.clone(),
            selected_id: self.selected_id,
        };
        // These wire-view fields are populated exclusively by RuntimeState.
        for session in &mut snapshot.sessions {
            session.tags.clear();
            for tab in &mut session.tabs {
                tab.runtime_present = false;
                tab.notifications.clear();
                tab.codex_activity = None;
            }
        }
        snapshot
    }
    fn metadata(&self) -> Metadata {
        Metadata {
            snapshot: self.snapshot(),
            archives: self.archives.clone(),
            archive_sequence: self.next_archive_id,
            project_sequence: self.next_project_id,
            session_sequence: self.next_id,
            tab_sequence: self.next_tab_id,
        }
    }
}
impl From<Metadata> for WorkspaceState {
    fn from(metadata: Metadata) -> Self {
        Self {
            projects: metadata.snapshot.projects,
            sessions: metadata.snapshot.sessions,
            selected_id: metadata.snapshot.selected_id,
            archives: metadata.archives,
            next_project_id: metadata.project_sequence,
            next_id: metadata.session_sequence,
            next_tab_id: metadata.tab_sequence,
            next_archive_id: metadata.archive_sequence,
        }
    }
}

#[derive(Default)]
pub(crate) struct WorkspacePersistence {
    store: Option<MetadataStore>,
    last_saved: Option<Metadata>,
}
impl WorkspacePersistence {
    pub(crate) fn open(
        directory: &std::path::Path,
        files: &dyn crate::system::SystemFiles,
    ) -> Result<(WorkspaceState, Self), String> {
        let store = MetadataStore::open_with(directory, files)?;
        let saved = store.load()?;
        Ok((
            WorkspaceState::from(saved.clone()),
            Self {
                store: Some(store),
                last_saved: Some(saved),
            },
        ))
    }
    pub(crate) fn save(&mut self, state: &mut WorkspaceState) -> Result<(), String> {
        for session in &mut state.sessions {
            session.normalize_layout();
        }
        let metadata = state.metadata();
        if let Some(store) = &mut self.store {
            if let Err(error) = store.save(&metadata) {
                if let Some(previous) = &self.last_saved {
                    *state = WorkspaceState::from(previous.clone());
                }
                return Err(error);
            }
            self.last_saved = Some(metadata);
        }
        Ok(())
    }
    pub(crate) fn update(
        &mut self,
        state: &mut WorkspaceState,
        update: MetadataUpdate,
    ) -> Result<(), String> {
        if let Some(store) = &mut self.store {
            store.update(&update)?;
        }
        update.apply(
            &mut state.projects,
            &mut state.sessions,
            &mut state.selected_id,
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
    pub(crate) fn saved_restart_flag(&self, id: u64) -> Option<bool> {
        self.last_saved
            .as_ref()?
            .snapshot
            .sessions
            .iter()
            .flat_map(|session| &session.tabs)
            .find(|tab| tab.id == id)
            .map(|tab| tab.resume_on_start)
    }
    #[cfg(test)]
    pub(crate) fn store(&self) -> Option<&MetadataStore> {
        self.store.as_ref()
    }
    #[cfg(test)]
    pub(crate) fn store_mut(&mut self) -> Option<&mut MetadataStore> {
        self.store.as_mut()
    }
    #[cfg(test)]
    pub(crate) fn last_saved(&self) -> Option<&Metadata> {
        self.last_saved.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durable_commit_and_rollback_need_no_runtime_owner() {
        let directory = std::env::temp_dir().join(format!(
            "ongleet-workspace-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&directory).unwrap();
        let files = crate::system::services().files;
        let (mut state, mut persistence) =
            WorkspacePersistence::open(&directory, files.as_ref()).unwrap();
        state.next_id = 41;
        state.next_tab_id = 73;
        persistence.save(&mut state).unwrap();
        persistence.store().unwrap().reject_writes();
        state.next_id = 99;
        state.next_tab_id = 100;
        assert!(persistence.save(&mut state).is_err());
        assert_eq!((state.next_id, state.next_tab_id), (41, 73));
        drop(persistence);
        let (restored, persistence) =
            WorkspacePersistence::open(&directory, files.as_ref()).unwrap();
        assert_eq!((restored.next_id, restored.next_tab_id), (41, 73));
        drop(persistence);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
