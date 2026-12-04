//! Two-phase job cancellation. Never wait while holding the workspace mutex.
use crate::session::{SessionRegistry, Snapshot};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

type Shared = Arc<Mutex<SessionRegistry>>;

#[cfg(test)]
#[path = "lifecycle_tests.rs"]
mod tests;

struct Reservation {
    shared: Shared,
    lease: crate::runtime::CleanupLease,
    released: bool,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        if let Ok(mut registry) = self.shared.lock() {
            registry.runtime.release_cleanup(&self.lease);
        }
    }
}

/// Prepare and reserve under the lock, await worker cleanup outside it, then
/// revalidate ownership and finalize atomically. Errors release reservations.
pub fn run<P, T>(
    shared: &Shared,
    shutdown: bool,
    prepare: impl FnOnce(&mut SessionRegistry) -> Result<(P, Vec<u64>), String>,
    finish: impl FnOnce(&mut SessionRegistry, P) -> Result<T, String>,
) -> Result<T, String> {
    run_with_effects(shared, shutdown, &[], prepare, |_| Ok(()), finish)
}

/// The reservation also protects native effects after workers finish cancelling.
fn run_with_effects<P, T>(
    shared: &Shared,
    shutdown: bool,
    sessions: &[u64],
    prepare: impl FnOnce(&mut SessionRegistry) -> Result<(P, Vec<u64>), String>,
    effects: impl FnOnce(&P) -> Result<(), String>,
    finish: impl FnOnce(&mut SessionRegistry, P) -> Result<T, String>,
) -> Result<T, String> {
    let (prepared, mut reservation) = {
        let mut registry = shared.lock().map_err(|e| e.to_string())?;
        registry.ensure_not_shutting_down()?;
        if shutdown && registry.runtime.has_cleanup() {
            return Err(
                "busy: Tab cleanup is already running; retry shutdown after it finishes".into(),
            );
        }
        for session in sessions {
            registry.ensure_session_available(*session)?;
        }
        let (prepared, mut tabs) = prepare(&mut registry)?;
        tabs.sort_unstable();
        tabs.dedup();
        // Ordinary SDK reads/writes need one atomic lock, with no reservation
        // or additional lock round trips when there is no cleanup to await.
        if tabs.is_empty() && sessions.is_empty() && !shutdown {
            effects(&prepared)?;
            return finish(&mut registry, prepared);
        }
        for tab in &tabs {
            registry.ensure_tab_available(*tab)?;
        }
        let lease = registry
            .runtime
            .reserve_cleanup(tabs, sessions.to_vec(), shutdown)?;
        (
            prepared,
            Reservation {
                shared: shared.clone(),
                lease,
                released: false,
            },
        )
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    while !reservation.lease.finished() {
        if Instant::now() >= deadline {
            return Err(
                "Plugin subprocess cleanup timed out; retry after pending work stops".into(),
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    effects(&prepared)?;
    // Declare the guard after the reservation so it drops first on all paths.
    let mut registry = shared.lock().map_err(|e| e.to_string())?;
    registry.runtime.finish_cleanup(&reservation.lease)?;
    reservation.released = true;
    finish(&mut registry, prepared)
}

fn terminal_tasks(
    registry: &SessionRegistry,
    tabs: &[u64],
) -> Vec<crate::terminal_session::TerminalClose> {
    tabs.iter()
        .filter_map(|tab| {
            registry
                .runtime
                .terminals
                .get(tab)
                .map(|terminal| terminal.close_task())
        })
        .collect()
}
fn close_terminals(tasks: &[crate::terminal_session::TerminalClose]) -> Result<(), String> {
    for task in tasks {
        task.execute()?;
    }
    Ok(())
}

pub fn close_tab(
    shared: &Shared,
    id: u64,
    confirmed: bool,
    archive: bool,
) -> Result<Snapshot, String> {
    run_with_effects(
        shared,
        false,
        &[],
        |registry| {
            let item = registry.prepare_tab_closure(id, confirmed, archive)?;
            Ok(((item, terminal_tasks(registry, &[id])), vec![id]))
        },
        |(_, tasks)| close_terminals(tasks),
        |registry, (item, _)| registry.finish_tab_closure(id, confirmed, item),
    )
}

pub fn close_session(shared: &Shared, id: u64, confirmed: bool) -> Result<Snapshot, String> {
    run_with_effects(
        shared,
        false,
        &[id],
        |registry| {
            let (item, tabs) = registry.prepare_session_closure(id, confirmed)?;
            let crate::session::archives::ArchivedItem::Session { session, project } = &item else {
                unreachable!()
            };
            let hook = registry.prepare_session_hook(session, project, false)?;
            let tasks = terminal_tasks(registry, &tabs);
            Ok(((item, hook, tasks), tabs))
        },
        |(_, hook, tasks)| {
            if let Some(hook) = hook {
                hook.execute()?;
            }
            close_terminals(tasks)
        },
        |registry, (item, _, _)| registry.finish_session_closure(id, confirmed, item),
    )
}

pub fn shutdown(shared: &Shared, confirmed: bool) -> Result<(), String> {
    run_with_effects(
        shared,
        true,
        &[],
        |registry| {
            registry.prepare_shutdown(confirmed)?;
            let tabs: Vec<_> = registry
                .workspace
                .sessions
                .iter()
                .flat_map(|session| session.tabs.iter().map(|tab| tab.id))
                .collect();
            Ok((terminal_tasks(registry, &tabs), tabs))
        },
        |tasks| close_terminals(tasks),
        |registry, _| registry.finish_shutdown(confirmed),
    )
}

pub fn stop_terminal(
    shared: &Shared,
    tab: u64,
    runtime: u64,
    attachment: &str,
) -> Result<(), String> {
    run_with_effects(
        shared,
        false,
        &[],
        |registry| {
            registry.runtime_tab(tab)?;
            if registry
                .runtime
                .sdk_attachments
                .get(&tab)
                .is_none_or(|value| value != attachment)
                || registry
                    .runtime
                    .terminals
                    .get(&tab)
                    .map(|terminal| terminal.id)
                    != Some(runtime)
            {
                return Err("PTY belongs to an unavailable tab/runtime".into());
            }
            registry.prepare_terminal_closure(&[tab], true)?;
            Ok((terminal_tasks(registry, &[tab]), vec![tab]))
        },
        |tasks| close_terminals(tasks),
        |registry, _| registry.terminate_session(runtime, true).map(|_| ()),
    )
}

pub fn attach(shared: &Shared, id: u64, attachment: String) -> Result<(), String> {
    run(
        shared,
        false,
        |registry| {
            registry.open_plugin_tab(id)?;
            Ok(((), vec![id]))
        },
        |registry, ()| {
            registry.open_plugin_tab(id)?;
            registry.prepare_plugin_attachment(id)?;
            registry.runtime.sdk_attachments.insert(id, attachment);
            Ok(())
        },
    )
}

pub fn detach(shared: &Shared, id: u64, attachment: &str) -> Result<(), String> {
    run(
        shared,
        false,
        |registry| {
            let current = registry
                .runtime
                .sdk_attachments
                .get(&id)
                .is_some_and(|value| value == attachment);
            Ok((current, if current { vec![id] } else { vec![] }))
        },
        |registry, current| {
            if current
                && registry
                    .runtime
                    .sdk_attachments
                    .get(&id)
                    .is_some_and(|value| value == attachment)
            {
                registry.cancel_plugin_work(id)?;
                registry.runtime.sdk_attachments.remove(&id);
                registry.set_tab_notification_focus(id, false)?;
            }
            Ok(())
        },
    )
}

impl SessionRegistry {
    pub(crate) fn ensure_not_shutting_down(&self) -> Result<(), String> {
        self.runtime.ensure_available()
    }
    pub(crate) fn ensure_tab_available(&self, tab: u64) -> Result<(), String> {
        self.ensure_not_shutting_down()?;
        if self.runtime.tab_reserved(tab)
            || self.workspace.sessions.iter().any(|session| {
                self.runtime.session_reserved(session.id)
                    && session.tabs.iter().any(|item| item.id == tab)
            })
        {
            return Err("busy: Tab cleanup is in progress".into());
        }
        Ok(())
    }
    pub(crate) fn ensure_session_available(&self, id: u64) -> Result<(), String> {
        self.ensure_not_shutting_down()?;
        if self.runtime.session_reserved(id) {
            return Err("busy: Session cleanup is in progress".into());
        }
        let session = self
            .workspace
            .sessions
            .iter()
            .find(|session| session.id == id)
            .ok_or("Session is unavailable")?;
        for tab in &session.tabs {
            self.ensure_tab_available(tab.id)?;
        }
        Ok(())
    }
}
