//! Targeted durable changes; publish their in-memory equivalent only after commit.
use super::*;
use crate::session::PluginData;

pub(crate) enum MetadataUpdate {
    SelectedSession(u64),
    TabSelection {
        session_id: u64,
        tab_id: u64,
        plugin_data: PluginData,
    },
    TabName {
        id: u64,
        name: String,
    },
    SessionDetails {
        id: u64,
        name: String,
        directory: String,
        project_id: u64,
        description: String,
    },
    ProjectDetails {
        id: u64,
        name: String,
        root: String,
    },
}

impl MetadataStore {
    /// Keep the existing immediate-transaction and durability policy, while
    /// changing only the owner row instead of replacing the workspace snapshot.
    pub(crate) fn update(&mut self, update: &MetadataUpdate) -> Result<(), String> {
        let result = (|| -> StorageResult<()> {
            let connection = self
                .connection
                .get_mut()
                .map_err(|_| "Session database lock poisoned")?;
            connection.immediate_transaction::<_, StorageError, _>(|connection| {
                let affected = match update {
                    MetadataUpdate::SelectedSession(id) => {
                        diesel::update(app_state::table.find(1_i64))
                            .set(app_state::selected_session_id.eq(Some(sql_id(*id)?)))
                            .execute(connection)?
                    }
                    MetadataUpdate::TabSelection {
                        session_id,
                        tab_id,
                        plugin_data,
                    } => {
                        // The active tab and the other split pane's selection
                        // are one durable change, represented by one row update.
                        diesel::update(sessions::table.find(sql_id(*session_id)?))
                            .set((
                                sessions::selected_tab_id.eq(Some(sql_id(*tab_id)?)),
                                sessions::plugin_data_json.eq(serde_json::to_string(plugin_data)?),
                            ))
                            .execute(connection)?
                    }
                    MetadataUpdate::TabName { id, name } => {
                        diesel::update(tab_definitions::table.find(sql_id(*id)?))
                            .set(tab_definitions::name.eq(name))
                            .execute(connection)?
                    }
                    MetadataUpdate::SessionDetails {
                        id,
                        name,
                        directory,
                        project_id,
                        description,
                    } => diesel::update(sessions::table.find(sql_id(*id)?))
                        .set((
                            sessions::name.eq(name),
                            sessions::base_directory.eq(directory),
                            sessions::project_id.eq(sql_id(*project_id)?),
                            sessions::description.eq(description),
                        ))
                        .execute(connection)?,
                    MetadataUpdate::ProjectDetails { id, name, root } => {
                        diesel::update(projects::table.find(sql_id(*id)?))
                            .set((projects::name.eq(name), projects::root_directory.eq(root)))
                            .execute(connection)?
                    }
                };
                if affected != 1 {
                    return Err("Metadata update target is unavailable".into());
                }
                Ok(())
            })
        })();
        result.map_err(|error| format!("Cannot save session metadata: {error}"))
    }
}

impl MetadataUpdate {
    /// Patch both live metadata and its rollback baseline with exactly the
    /// fields committed to SQLite. Callers validate target IDs before writing.
    pub(crate) fn apply(
        &self,
        projects: &mut [Project],
        sessions: &mut [Session],
        selected: &mut Option<u64>,
    ) {
        match self {
            Self::SelectedSession(id) => *selected = Some(*id),
            Self::TabSelection {
                session_id,
                tab_id,
                plugin_data,
            } => {
                let session = sessions
                    .iter_mut()
                    .find(|session| session.id == *session_id)
                    .expect("Validated session ID");
                session.selected_tab_id = Some(*tab_id);
                session.plugin_data = plugin_data.clone();
            }
            Self::TabName { id, name } => {
                let tab = sessions
                    .iter_mut()
                    .flat_map(|session| &mut session.tabs)
                    .find(|tab| tab.id == *id)
                    .expect("Validated tab ID");
                tab.name = name.clone();
            }
            Self::SessionDetails {
                id,
                name,
                directory,
                project_id,
                description,
            } => {
                let session = sessions
                    .iter_mut()
                    .find(|session| session.id == *id)
                    .expect("Validated session ID");
                session.name = name.clone();
                session.base_directory = directory.clone();
                session.project_id = *project_id;
                session.description = description.clone();
            }
            Self::ProjectDetails { id, name, root } => {
                let project = projects
                    .iter_mut()
                    .find(|project| project.id == *id)
                    .expect("Validated project ID");
                project.name = name.clone();
                project.root_directory = root.clone();
            }
        }
    }
}
