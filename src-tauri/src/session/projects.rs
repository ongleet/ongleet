use super::{valid_name, validate_directory, SessionRegistry, Snapshot};
use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: u64,
    pub name: String,
    pub root_directory: String,
    pub display_order: usize,
    pub collapsed: bool,
}

impl SessionRegistry {
    pub fn project(&self, id: u64) -> Result<&Project, String> {
        self.workspace
            .projects
            .iter()
            .find(|g| g.id == id)
            .ok_or("Project is unavailable".into())
    }

    pub fn session_project(&self, id: u64) -> Result<u64, String> {
        self.workspace
            .sessions
            .iter()
            .find(|w| w.id == id)
            .map(|w| w.project_id)
            .ok_or("Session is unavailable".into())
    }

    pub fn create_project(&mut self, name: String, root: String) -> Result<Snapshot, String> {
        let name = valid_name(name)?;
        validate_directory(&root)?;
        self.workspace.next_project_id += 1;
        self.workspace.projects.push(Project {
            id: self.workspace.next_project_id,
            name,
            root_directory: root,
            display_order: self.workspace.projects.len(),
            collapsed: false,
        });
        self.persist()
    }

    pub fn update_project(
        &mut self,
        id: u64,
        name: String,
        root: String,
    ) -> Result<Snapshot, String> {
        let name = valid_name(name)?;
        if self.project(id)?.root_directory != root {
            validate_directory(&root)?;
        }
        let group = self.project(id)?;
        if group.name == name && group.root_directory == root {
            return Ok(self.snapshot());
        }
        self.persist_update(crate::storage::MetadataUpdate::ProjectDetails { id, name, root })
    }

    pub fn fold_project(&mut self, id: u64, collapsed: bool) -> Result<Snapshot, String> {
        self.project(id)?;
        self.workspace
            .projects
            .iter_mut()
            .find(|g| g.id == id)
            .unwrap()
            .collapsed = collapsed;
        self.persist()
    }

    pub fn reorder_project(&mut self, id: u64, position: usize) -> Result<Snapshot, String> {
        if position >= self.workspace.projects.len() {
            return Err("Invalid project position".into());
        }
        let index = self
            .workspace
            .projects
            .iter()
            .position(|project| project.id == id)
            .ok_or("Project is unavailable")?;
        let project = self.workspace.projects.remove(index);
        self.workspace.projects.insert(position, project);
        for (order, project) in self.workspace.projects.iter_mut().enumerate() {
            project.display_order = order;
        }
        self.persist()
    }

    pub fn close_project(&mut self, id: u64) -> Result<Snapshot, String> {
        self.project(id)?;
        if self.workspace.sessions.iter().any(|w| w.project_id == id) {
            return Err("Move or close this project's sessions before deleting it".into());
        }
        self.workspace.projects.retain(|g| g.id != id);
        for (order, group) in self.workspace.projects.iter_mut().enumerate() {
            group.display_order = order;
        }
        self.persist()
    }
}
