//! Targeted durable changes; publish their in-memory equivalent only after commit.
use super::*;
use crate::session::PluginData;

pub(crate) struct RestartState {
    pub tab_id: u64,
    pub resume_on_start: bool,
}

pub(crate) enum MetadataUpdate {
    RestartFlags(Vec<RestartState>),
    OpenTab {
        session_id: u64,
        tab_id: u64,
        resume_on_start: bool,
        selected_tab_id: Option<u64>,
        session_data: PluginData,
    },
    CloseTab {
        session_id: u64,
        tab_id: u64,
        selected_tab_id: Option<u64>,
        session_data: PluginData,
        tab_data: PluginData,
    },
    SelectedSession(u64),
    TabSelection {
        session_id: u64,
        tab_id: u64,
        plugin_data: PluginData,
    },
    TabName {
        id: u64,
        name: String,
        plugin_data: PluginData,
    },
    TabConfig {
        id: u64,
        version: u32,
        config: serde_json::Value,
    },
    TabData {
        id: u64,
        plugin_data: PluginData,
    },
    SessionData {
        id: u64,
        plugin_data: PluginData,
        pull_request: Option<crate::core::pull_request_compat::Association>,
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
    /// changing only affected rows instead of replacing the workspace snapshot.
    pub(crate) fn update(&mut self, update: &MetadataUpdate) -> Result<(), String> {
        let result = (|| -> StorageResult<()> {
            let connection = self
                .connection
                .get_mut()
                .map_err(|_| "Session database lock poisoned")?;
            connection.immediate_transaction::<_, StorageError, _>(|connection| {
                if let MetadataUpdate::RestartFlags(flags) = update {
                    if flags.is_empty() {
                        // Cleanup still needs a write barrier when all restart
                        // flags already match, or the session has no openings.
                        require_one(
                            diesel::update(app_state::table.find(1_i64))
                                .set(
                                    app_state::selected_session_id
                                        .eq(app_state::selected_session_id),
                                )
                                .execute(connection)?,
                        )?;
                    }
                    for flag in flags {
                        require_one(
                            diesel::update(open_tabs::table.find(sql_id(flag.tab_id)?))
                                .set(open_tabs::resume_on_start.eq(flag.resume_on_start))
                                .execute(connection)?,
                        )?;
                    }
                    return Ok(());
                }
                let affected = match update {
                    MetadataUpdate::RestartFlags(_) => unreachable!(),
                    MetadataUpdate::OpenTab {
                        session_id,
                        tab_id,
                        resume_on_start,
                        selected_tab_id,
                        session_data,
                    } => {
                        require_one(
                            diesel::insert_into(open_tabs::table)
                                .values(OpeningRow {
                                    definition_id: sql_id(*tab_id)?,
                                    resume_on_start: *resume_on_start,
                                })
                                .execute(connection)?,
                        )?;
                        diesel::update(sessions::table.find(sql_id(*session_id)?))
                            .set((
                                sessions::selected_tab_id
                                    .eq(selected_tab_id.map(sql_id).transpose()?),
                                sessions::plugin_data_json.eq(serde_json::to_string(session_data)?),
                            ))
                            .execute(connection)?
                    }
                    MetadataUpdate::CloseTab {
                        session_id,
                        tab_id,
                        selected_tab_id,
                        session_data,
                        tab_data,
                    } => {
                        // Closing an already-closed definition is idempotent.
                        diesel::delete(open_tabs::table.find(sql_id(*tab_id)?))
                            .execute(connection)?;
                        require_one(
                            diesel::update(tab_definitions::table.find(sql_id(*tab_id)?))
                                .set(
                                    tab_definitions::plugin_data_json
                                        .eq(serde_json::to_string(tab_data)?),
                                )
                                .execute(connection)?,
                        )?;
                        diesel::update(sessions::table.find(sql_id(*session_id)?))
                            .set((
                                sessions::selected_tab_id
                                    .eq(selected_tab_id.map(sql_id).transpose()?),
                                sessions::plugin_data_json.eq(serde_json::to_string(session_data)?),
                            ))
                            .execute(connection)?
                    }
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
                    MetadataUpdate::TabName {
                        id,
                        name,
                        plugin_data,
                    } => diesel::update(tab_definitions::table.find(sql_id(*id)?))
                        .set((
                            tab_definitions::name.eq(name),
                            tab_definitions::plugin_data_json
                                .eq(serde_json::to_string(plugin_data)?),
                        ))
                        .execute(connection)?,
                    MetadataUpdate::TabConfig {
                        id,
                        version,
                        config,
                    } => diesel::update(tab_definitions::table.find(sql_id(*id)?))
                        .set(tab_definitions::config_json.eq(serde_json::to_string(
                            &StoredConfig {
                                version: *version,
                                config: config.clone(),
                            },
                        )?))
                        .execute(connection)?,
                    MetadataUpdate::TabData { id, plugin_data } => {
                        diesel::update(tab_definitions::table.find(sql_id(*id)?))
                            .set(
                                tab_definitions::plugin_data_json
                                    .eq(serde_json::to_string(plugin_data)?),
                            )
                            .execute(connection)?
                    }
                    MetadataUpdate::SessionData {
                        id,
                        plugin_data,
                        pull_request,
                    } => {
                        // Keep the legacy PR column consistent with its authoritative
                        // namespace in the same statement and transaction.
                        diesel::update(sessions::table.find(sql_id(*id)?))
                            .set((
                                sessions::plugin_data_json.eq(serde_json::to_string(plugin_data)?),
                                sessions::pull_request_json.eq(pull_request
                                    .as_ref()
                                    .map(serde_json::to_string)
                                    .transpose()?),
                            ))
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
                require_one(affected)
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
            Self::RestartFlags(flags) => {
                for flag in flags {
                    let tab = sessions
                        .iter_mut()
                        .flat_map(|session| &mut session.tabs)
                        .find(|tab| tab.id == flag.tab_id)
                        .expect("Validated tab ID");
                    tab.resume_on_start = flag.resume_on_start;
                }
            }
            Self::OpenTab {
                session_id,
                tab_id,
                resume_on_start,
                selected_tab_id,
                session_data,
            } => {
                let session = sessions
                    .iter_mut()
                    .find(|session| session.id == *session_id)
                    .expect("Validated session ID");
                session.selected_tab_id = *selected_tab_id;
                session.plugin_data = session_data.clone();
                let tab = session
                    .tabs
                    .iter_mut()
                    .find(|tab| tab.id == *tab_id)
                    .expect("Validated tab ID");
                tab.is_open = true;
                tab.resume_on_start = *resume_on_start;
            }
            Self::CloseTab {
                session_id,
                tab_id,
                selected_tab_id,
                session_data,
                tab_data,
            } => {
                let session = sessions
                    .iter_mut()
                    .find(|session| session.id == *session_id)
                    .expect("Validated session ID");
                session.selected_tab_id = *selected_tab_id;
                session.plugin_data = session_data.clone();
                let tab = session
                    .tabs
                    .iter_mut()
                    .find(|tab| tab.id == *tab_id)
                    .expect("Validated tab ID");
                tab.is_open = false;
                tab.resume_on_start = false;
                tab.plugin_data = tab_data.clone();
            }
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
            Self::TabName {
                id,
                name,
                plugin_data,
            } => {
                let tab = sessions
                    .iter_mut()
                    .flat_map(|session| &mut session.tabs)
                    .find(|tab| tab.id == *id)
                    .expect("Validated tab ID");
                tab.name = name.clone();
                tab.plugin_data = plugin_data.clone();
            }
            Self::TabConfig {
                id,
                version,
                config,
            } => {
                let tab = sessions
                    .iter_mut()
                    .flat_map(|session| &mut session.tabs)
                    .find(|tab| tab.id == *id)
                    .expect("Validated tab ID");
                tab.config_version = *version;
                tab.config = config.clone();
            }
            Self::TabData { id, plugin_data } => {
                let tab = sessions
                    .iter_mut()
                    .flat_map(|session| &mut session.tabs)
                    .find(|tab| tab.id == *id)
                    .expect("Validated tab ID");
                tab.plugin_data = plugin_data.clone();
            }
            Self::SessionData {
                id,
                plugin_data,
                pull_request,
            } => {
                let session = sessions
                    .iter_mut()
                    .find(|session| session.id == *id)
                    .expect("Validated session ID");
                session.plugin_data = plugin_data.clone();
                session.pull_request = pull_request.clone();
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

fn require_one(affected: usize) -> StorageResult<()> {
    if affected != 1 {
        return Err("Metadata update target is unavailable".into());
    }
    Ok(())
}
