//! Owns live resources independently of durable workspace rollback.
use crate::terminal_session::TerminalSession;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct RuntimeState {
    pub(crate) archive_cleanup_error: Option<String>,
    pub(crate) next_terminal_id: u64,
    // Keyed by tab ID, never by navigation selection or session position.
    pub(crate) terminals: HashMap<u64, TerminalSession>,
    pub(crate) codex_activity: HashMap<u64, crate::codex::Activity>,
    pub(crate) tab_notifications: HashMap<u64, std::collections::BTreeMap<String, u32>>,
    pub(crate) focused_tabs: std::collections::HashSet<u64>,
    pub(crate) completed_turns: HashMap<u64, (String, u64)>,
    pub(crate) file_watches: HashMap<u64, crate::core::fs::watch::Watch>,
    pub(crate) interactions: crate::core::interactions::Broker,
    pub(crate) sdk_attachments: HashMap<u64, String>,
    pub(crate) http_jobs: HashMap<(u64, String), std::sync::Arc<crate::plugins::Job>>,
    pub(crate) plugin_jobs: HashMap<u64, std::sync::Arc<crate::plugins::Job>>,
    cleanup_reservations: HashMap<u64, std::sync::Arc<()>>,
    shutdown_reservation: Option<std::sync::Arc<()>>,
    session_cleanup_reservations: HashMap<u64, std::sync::Arc<()>>,
    pub(crate) shutdown_complete: bool,
}
/// Identity-bound cleanup claim; captured jobs can be awaited without the owner lock.
pub(crate) struct CleanupLease {
    identity: Arc<()>,
    pub(crate) tabs: Vec<u64>,
    sessions: Vec<u64>,
    shutdown: bool,
    jobs: Vec<Arc<crate::plugins::Job>>,
}
impl CleanupLease {
    pub(crate) fn finished(&self) -> bool {
        self.jobs
            .iter()
            .all(|job| job.finished.load(std::sync::atomic::Ordering::Acquire))
    }
}
impl RuntimeState {
    pub(crate) fn has_cleanup(&self) -> bool {
        !self.cleanup_reservations.is_empty() || !self.session_cleanup_reservations.is_empty()
    }
    pub(crate) fn tab_reserved(&self, id: u64) -> bool {
        self.cleanup_reservations.contains_key(&id)
    }
    pub(crate) fn session_reserved(&self, id: u64) -> bool {
        self.session_cleanup_reservations.contains_key(&id)
    }
    pub(crate) fn shutdown_reserved(&self) -> bool {
        self.shutdown_reservation.is_some()
    }

    /// Release every bounded CLI wait; their terminals may outlive this call.
    pub(crate) fn release_waits(&self) {
        for terminal in self.terminals.values() {
            terminal.watch.close();
        }
    }

    pub(crate) fn finish_shutdown(&mut self, confirmed: bool) -> Result<(), String> {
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
            self.close_terminal(id, confirmed)?;
        }
        self.shutdown_complete = true;
        Ok(())
    }
    pub(crate) fn close_terminal(&mut self, id: u64, confirmed: bool) -> Result<u64, String> {
        let key = self
            .terminals
            .iter()
            .find(|(_, s)| s.id == id)
            .map(|(key, _)| *key)
            .ok_or("Session is unavailable")?;
        if !confirmed
            && matches!(
                self.terminals.get_mut(&key).unwrap().status()?,
                crate::terminal_session::Status::Running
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

    pub(crate) fn project(
        &self,
        mut snapshot: crate::session::Snapshot,
    ) -> crate::session::Snapshot {
        for session in &mut snapshot.sessions {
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
                if let Some(activity) = tab.codex_activity {
                    tab.program_status =
                        crate::terminal_session::program_status::Record::from_activity(
                            activity,
                            crate::session::activity_provider(tab),
                        )
                        .into_iter()
                        .collect();
                } else if !crate::session::is_wrapper_tab(tab) {
                    if let Some(terminal) = self.terminals.get(&tab.id) {
                        let status = terminal.program_status.lock().unwrap();
                        tab.program_status = status.records();
                        if status.unread > 0 {
                            tab.notifications
                                .insert("program-status".into(), status.unread);
                        }
                    }
                }
            }
            if let Some(tag) = crate::session::program_summary(&session.tabs) {
                session.tags.push(tag);
            }
            session.tags.retain(|tag| {
                !tag.name.eq_ignore_ascii_case("Codex")
                    && !tag.name.eq_ignore_ascii_case("Claude Code")
                    && !tag.name.eq_ignore_ascii_case("Claude")
                    && !tag.name.eq_ignore_ascii_case("OpenCode")
            });
            use crate::codex::Provider;
            for provider in [Provider::Codex, Provider::Claude, Provider::OpenCode] {
                if let Some(tag) = crate::session::agent_summary(&session.tabs, provider) {
                    session.tags.push(tag);
                }
            }
            session.tags.sort_by(|a, b| b.priority.cmp(&a.priority));
        }
        snapshot
    }
    /// Record agent activity, badging unviewed tabs when it starts waiting on the user.
    pub(crate) fn set_activity(&mut self, id: u64, activity: crate::codex::Activity) {
        use crate::codex::Activity::{Approval, Question};
        let previous = self.codex_activity.insert(id, activity.clone());
        if !matches!(activity, Question | Approval) {
            if let Some(entries) = self.tab_notifications.get_mut(&id) {
                entries.remove("agent-question");
            }
        } else if previous != Some(activity) && !self.focused_tabs.contains(&id) {
            let entries = self.tab_notifications.entry(id).or_default();
            entries.insert("agent-question".into(), 1);
        }
    }

    pub(crate) fn set_notification(
        &mut self,
        id: u64,
        key: String,
        count: u32,
    ) -> Result<(), String> {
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

    pub(crate) fn focus_notification(&mut self, id: u64, focused: bool) -> bool {
        let status_changed = self.terminals.get(&id).is_some_and(|terminal| {
            let mut status = terminal.program_status.lock().unwrap();
            let changed = focused && status.unread > 0;
            status.focus(focused);
            changed
        });
        if focused {
            let changed = self.focused_tabs.insert(id);
            let cleared = self.tab_notifications.remove(&id).is_some();
            changed || cleared || status_changed
        } else {
            self.focused_tabs.remove(&id)
        }
    }
    pub(crate) fn ensure_tab_available(&self, tab: u64) -> Result<(), String> {
        self.ensure_available()?;
        if self.cleanup_reservations.contains_key(&tab) {
            return Err("busy: Tab cleanup is in progress".into());
        }
        Ok(())
    }

    pub(crate) fn reserve_cleanup(
        &mut self,
        tabs: Vec<u64>,
        sessions: Vec<u64>,
        shutdown: bool,
    ) -> Result<CleanupLease, String> {
        self.ensure_available()?;
        if shutdown
            && (!self.cleanup_reservations.is_empty()
                || !self.session_cleanup_reservations.is_empty())
        {
            return Err(
                "busy: Tab cleanup is already running; retry shutdown after it finishes".into(),
            );
        }
        if tabs
            .iter()
            .any(|id| self.cleanup_reservations.contains_key(id))
            || sessions
                .iter()
                .any(|id| self.session_cleanup_reservations.contains_key(id))
        {
            return Err("busy: Cleanup is already running".into());
        }
        let identity = Arc::new(());
        let jobs = self.jobs_for_tabs(&tabs);
        for job in &jobs {
            job.cancel.store(true, std::sync::atomic::Ordering::Release);
        }
        for id in &tabs {
            self.cleanup_reservations.insert(*id, identity.clone());
        }
        for id in &sessions {
            self.session_cleanup_reservations
                .insert(*id, identity.clone());
        }
        if shutdown {
            self.shutdown_reservation = Some(identity.clone());
        }
        Ok(CleanupLease {
            identity,
            tabs,
            sessions,
            shutdown,
            jobs,
        })
    }
    pub(crate) fn release_cleanup(&mut self, lease: &CleanupLease) {
        self.cleanup_reservations
            .retain(|_, owner| !Arc::ptr_eq(owner, &lease.identity));
        self.session_cleanup_reservations
            .retain(|_, owner| !Arc::ptr_eq(owner, &lease.identity));
        if self
            .shutdown_reservation
            .as_ref()
            .is_some_and(|owner| Arc::ptr_eq(owner, &lease.identity))
        {
            self.shutdown_reservation = None;
        }
    }
    pub(crate) fn finish_cleanup(&mut self, lease: &CleanupLease) -> Result<(), String> {
        if lease.tabs.iter().any(|id| {
            !self
                .cleanup_reservations
                .get(id)
                .is_some_and(|owner| Arc::ptr_eq(owner, &lease.identity))
        }) || lease.sessions.iter().any(|id| {
            !self
                .session_cleanup_reservations
                .get(id)
                .is_some_and(|owner| Arc::ptr_eq(owner, &lease.identity))
        }) || (lease.shutdown
            && !self
                .shutdown_reservation
                .as_ref()
                .is_some_and(|owner| Arc::ptr_eq(owner, &lease.identity)))
        {
            return Err("unavailable: Cleanup ownership changed".into());
        }
        if !lease.finished() {
            return Err("busy: Plugin cleanup is still running".into());
        }
        self.cancel_plugin_jobs(&lease.tabs)?;
        self.release_cleanup(lease);
        Ok(())
    }
    pub(crate) fn ensure_available(&self) -> Result<(), String> {
        if self.shutdown_reservation.is_some() || self.shutdown_complete {
            return Err("busy: Application shutdown is in progress".into());
        }
        Ok(())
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
        // Application lifecycle services await completion outside the registry lock.
        if jobs.iter().any(|job| !job.finished.load(Ordering::Acquire)) {
            return Err("busy: Plugin cleanup is still running".into());
        }
        self.http_jobs.retain(|(id, _), _| !tabs.contains(id));
        for id in tabs {
            self.plugin_jobs.remove(id);
        }
        Ok(())
    }
    pub(crate) fn jobs_for_tabs(&self, tabs: &[u64]) -> Vec<Arc<crate::plugins::Job>> {
        self.plugin_jobs
            .iter()
            .filter(|(tab, _)| tabs.contains(tab))
            .map(|(_, job)| job.clone())
            .chain(
                self.http_jobs
                    .iter()
                    .filter(|((tab, _), _)| tabs.contains(tab))
                    .map(|(_, job)| job.clone()),
            )
            .collect()
    }
    pub(crate) fn admit_http(
        &mut self,
        tab: u64,
        token: String,
    ) -> Result<Arc<crate::plugins::Job>, String> {
        self.ensure_tab_available(tab)?;
        if self.http_jobs.len() >= 32
            || self.http_jobs.keys().filter(|(id, _)| *id == tab).count() >= 4
        {
            return Err("HTTP concurrency limit exceeded".into());
        }
        let key = (tab, token);
        if self.http_jobs.contains_key(&key) {
            return Err("HTTP request already running".into());
        }
        let job = Arc::new(crate::plugins::Job::default());
        self.http_jobs.insert(key, job.clone());
        Ok(job)
    }
    pub(crate) fn admit_process(&mut self, tab: u64) -> Result<Arc<crate::plugins::Job>, String> {
        self.ensure_tab_available(tab)?;
        if self.plugin_jobs.len() >= 32 {
            return Err("Active job limit 32".into());
        }
        if self.plugin_jobs.contains_key(&tab) {
            return Err("A process request is already running".into());
        }
        let job = Arc::new(crate::plugins::Job::default());
        self.plugin_jobs.insert(tab, job.clone());
        Ok(job)
    }
    pub(crate) fn finish_http(&mut self, key: &(u64, String), job: &Arc<crate::plugins::Job>) {
        if self
            .http_jobs
            .get(key)
            .is_some_and(|current| Arc::ptr_eq(current, job))
        {
            self.http_jobs.remove(key);
        }
    }
    pub(crate) fn finish_process(&mut self, tab: u64, job: &Arc<crate::plugins::Job>) {
        if self
            .plugin_jobs
            .get(&tab)
            .is_some_and(|current| Arc::ptr_eq(current, job))
        {
            self.plugin_jobs.remove(&tab);
        }
    }
}
impl Drop for RuntimeState {
    fn drop(&mut self) {
        for cancel in self.plugin_jobs.values().chain(self.http_jobs.values()) {
            cancel
                .cancel
                .store(true, std::sync::atomic::Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn cleanup_blocks_admission_and_stale_claim_cannot_release_replacement() {
        let mut runtime = RuntimeState::default();
        let process = runtime.admit_process(1).unwrap();
        let http = runtime.admit_http(1, "request".into()).unwrap();
        let claim = runtime.reserve_cleanup(vec![1], vec![7], false).unwrap();
        assert!(process.cancel.load(Ordering::Acquire));
        assert!(http.cancel.load(Ordering::Acquire));
        assert!(runtime.admit_process(1).is_err());
        assert!(runtime.admit_http(1, "late".into()).is_err());
        assert!(runtime.admit_process(2).is_ok());
        process.finished.store(true, Ordering::Release);
        assert!(runtime.finish_cleanup(&claim).is_err());
        http.finished.store(true, Ordering::Release);
        runtime.finish_cleanup(&claim).unwrap();
        let replacement = runtime.reserve_cleanup(vec![1], vec![7], false).unwrap();
        runtime.release_cleanup(&claim);
        assert!(runtime.finish_cleanup(&claim).is_err());
        assert!(runtime.admit_process(1).is_err());
        runtime.finish_cleanup(&replacement).unwrap();
        assert!(runtime.admit_process(1).is_ok());
    }

    #[test]
    fn late_completion_preserves_new_jobs_and_owner_drop_cancels_them() {
        let mut runtime = RuntimeState::default();
        let old_process = runtime.admit_process(1).unwrap();
        let old_http = runtime.admit_http(1, "request".into()).unwrap();
        old_process.finished.store(true, Ordering::Release);
        old_http.finished.store(true, Ordering::Release);
        runtime.cancel_plugin_jobs(&[1]).unwrap();
        let process = runtime.admit_process(1).unwrap();
        let http = runtime.admit_http(1, "request".into()).unwrap();
        runtime.finish_process(1, &old_process);
        runtime.finish_http(&(1, "request".into()), &old_http);
        assert!(runtime.admit_process(1).is_err());
        assert!(runtime.admit_http(1, "request".into()).is_err());
        drop(runtime);
        assert!(process.cancel.load(Ordering::Acquire));
        assert!(http.cancel.load(Ordering::Acquire));
    }

    #[test]
    fn waiting_agents_badge_unviewed_tabs_until_answered_or_viewed() {
        use crate::codex::Activity::{Approval, Question, Working};
        let mut runtime = RuntimeState::default();
        let badged = |runtime: &RuntimeState| {
            runtime
                .tab_notifications
                .get(&1)
                .is_some_and(|entries| entries.contains_key("agent-question"))
        };
        for waiting in [Question, Approval] {
            runtime.set_activity(1, waiting);
            assert!(badged(&runtime));
            runtime.set_activity(1, Working);
            assert!(!badged(&runtime));
        }
        runtime.set_activity(1, Question);
        runtime.focus_notification(1, true);
        runtime.set_activity(1, Approval);
        assert!(!badged(&runtime));
        runtime.focus_notification(1, false);
        runtime.set_activity(1, Approval);
        assert!(!badged(&runtime));
    }

    #[test]
    fn job_limits_preserve_unrelated_capacity_and_release_finished_slots() {
        let mut runtime = RuntimeState::default();
        for token in 0..4 {
            runtime.admit_http(1, token.to_string()).unwrap();
        }
        assert!(runtime.admit_http(1, "overflow".into()).is_err());
        for tab in 2..30 {
            runtime.admit_http(tab, "request".into()).unwrap();
        }
        assert!(runtime.admit_http(30, "overflow".into()).is_err());
        let job = runtime.http_jobs[&(1, "0".into())].clone();
        runtime.finish_http(&(1, "0".into()), &job);
        assert!(runtime.admit_http(30, "available".into()).is_ok());
        for tab in 1..=32 {
            runtime.admit_process(tab).unwrap();
        }
        assert!(runtime.admit_process(33).is_err());
        let job = runtime.plugin_jobs[&1].clone();
        runtime.finish_process(1, &job);
        assert!(runtime.admit_process(33).is_ok());
    }
}
