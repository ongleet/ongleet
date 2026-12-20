//! Event-driven observation of one terminal runtime for bounded CLI waits.
//!
//! Status and output changes bump generation counters and notify waiters; no
//! thread polls. A token captures a runtime identity plus both generations, so a
//! later wait can require changes that happened after an input write.
use super::program_status::{Record, State};
use serde::Serialize;
use std::sync::{Condvar, Mutex};
use std::time::Instant;

/// Ranked like the sidebar's Tools summary: the most urgent record wins.
pub fn representative(records: &[Record]) -> Option<(State, Option<String>)> {
    [
        State::Blocked,
        State::Error,
        State::Done,
        State::Working,
        State::Idle,
    ]
    .into_iter()
    .find_map(|state| {
        records
            .iter()
            .find(|record| record.state == state)
            .map(|record| (state, record.kind.clone()))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub runtime: u64,
    pub status: u64,
    pub output: u64,
}

impl Token {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let token = Self {
            runtime: parts.next()?.parse().ok()?,
            status: parts.next()?.parse().ok()?,
            output: parts.next()?.parse().ok()?,
        };
        parts.next().is_none().then_some(token)
    }
}

impl std::fmt::Display for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.runtime, self.status, self.output)
    }
}

#[derive(Default)]
struct Inner {
    status: u64,
    output: u64,
    osc: Option<(State, Option<String>)>,
    // Wrapper tabs use hook activity exclusively, matching snapshot projection.
    hooks: Option<Option<(State, Option<String>)>>,
    osc_transitions: u64,
    // A source saw a new state episode even if the final state looks unchanged.
    episode: bool,
    since: u64,
    exited: Option<u32>,
    closed: bool,
    waiters: usize,
}

impl Inner {
    fn effective(&self) -> Option<&(State, Option<String>)> {
        match &self.hooks {
            Some(hooks) => hooks.as_ref(),
            None => self.osc.as_ref(),
        }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Observation {
    pub state: Option<State>,
    pub kind: Option<String>,
    pub exited: Option<u32>,
    pub closed: bool,
    /// Status generation at which the current state began.
    pub since: u64,
    pub status: u64,
    pub output: u64,
}

pub struct Watch {
    runtime: u64,
    inner: Mutex<Inner>,
    changed: Condvar,
}

impl Watch {
    pub fn new(runtime: u64, wrapper: bool) -> Self {
        Self {
            runtime,
            inner: Mutex::new(Inner {
                hooks: wrapper.then_some(None),
                ..Default::default()
            }),
            changed: Condvar::new(),
        }
    }

    /// Wrapper identity comes from the tab definition, known only to the registry.
    pub fn set_wrapper(&self, wrapper: bool) {
        self.update(|inner| {
            if wrapper != inner.hooks.is_some() {
                inner.hooks = wrapper.then_some(None);
            }
        });
    }

    pub fn runtime(&self) -> u64 {
        self.runtime
    }

    pub fn token(&self) -> Token {
        let inner = self.inner.lock().unwrap();
        Token {
            runtime: self.runtime,
            status: inner.status,
            output: inner.output,
        }
    }

    fn update(&self, apply: impl FnOnce(&mut Inner)) {
        let mut inner = self.inner.lock().unwrap();
        let before = inner.effective().cloned();
        let ended = (inner.exited, inner.closed);
        apply(&mut inner);
        let state_changed =
            std::mem::take(&mut inner.episode) || inner.effective().cloned() != before;
        if state_changed || (inner.exited, inner.closed) != ended {
            inner.status += 1;
            if state_changed {
                inner.since = inner.status;
            }
            self.changed.notify_all();
        }
    }

    /// `transitions` comes from the parser: a working report superseded by
    /// idle within one PTY read still starts a new idle episode.
    pub fn set_osc(&self, records: &[Record], transitions: u64) {
        let state = representative(records);
        self.update(|inner| {
            if inner.osc_transitions != transitions {
                inner.osc_transitions = transitions;
                inner.episode = inner.hooks.is_none() && state.is_some();
            }
            inner.osc = state;
        });
    }

    /// Hook notifications read the latest activity, so a fast turn can be
    /// observed only as idle; `completed` marks a newly counted response.
    pub fn set_hooks(&self, activity: Option<crate::codex::Activity>, completed: bool) {
        let state = activity
            .and_then(|activity| Record::from_activity(activity, crate::codex::Provider::Codex))
            .map(|record| (record.state, record.kind));
        self.update(|inner| {
            if inner.hooks.is_some() {
                inner.episode = completed && state.is_some();
                inner.hooks = Some(state);
            }
        });
    }

    pub fn exit(&self, code: u32) {
        self.update(|inner| {
            inner.exited.get_or_insert(code);
        });
    }

    /// Also used to release waiters when the application shuts down.
    pub fn close(&self) {
        self.update(|inner| inner.closed = true);
    }

    pub fn output(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.output = inner.output.wrapping_add(1);
        if inner.waiters > 0 {
            self.changed.notify_all();
        }
    }

    pub fn observe(&self) -> Observation {
        observation(&self.inner.lock().unwrap())
    }

    /// Block until `ready` accepts an observation or the deadline passes.
    /// Returns the last observation and whether `ready` accepted it.
    pub fn wait_until(
        &self,
        deadline: Instant,
        mut ready: impl FnMut(&Observation) -> bool,
    ) -> (Observation, bool) {
        let mut inner = self.inner.lock().unwrap();
        inner.waiters += 1;
        let result = loop {
            let current = observation(&inner);
            if ready(&current) {
                break (current, true);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break (current, false);
            }
            inner = self.changed.wait_timeout(inner, remaining).unwrap().0;
        };
        inner.waiters -= 1;
        result
    }
}

fn observation(inner: &Inner) -> Observation {
    let effective = inner.effective();
    Observation {
        state: effective.map(|(state, _)| state.clone()),
        kind: effective.and_then(|(_, kind)| kind.clone()),
        exited: inner.exited,
        closed: inner.closed,
        since: inner.since,
        status: inner.status,
        output: inner.output,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    fn record(state: State) -> Record {
        Record {
            id: String::new(),
            state,
            app: None,
            kind: None,
            progress: None,
            title: None,
            message: None,
            source: "osc",
        }
    }

    #[test]
    fn token_round_trips_and_rejects_malformed_text() {
        let token = Token {
            runtime: 3,
            status: 4,
            output: 5,
        };
        assert_eq!(Token::parse(&token.to_string()), Some(token));
        for text in ["", "1.2", "1.2.3.4", "a.2.3", "1.-2.3", "1..3"] {
            assert_eq!(Token::parse(text), None, "{text}");
        }
    }

    #[test]
    fn since_advances_only_when_the_effective_state_changes() {
        let watch = Watch::new(1, false);
        watch.set_osc(&[record(State::Idle)], 1);
        let idle_since = watch.observe().since;
        // Output without status reports keeps the same parser count.
        watch.set_osc(&[record(State::Idle)], 1);
        assert_eq!(watch.observe().since, idle_since);
        watch.set_osc(&[record(State::Working)], 2);
        watch.set_osc(&[record(State::Idle)], 3);
        assert!(watch.observe().since > idle_since);
        // working→idle parsed within one read: only the count reveals it.
        let before = watch.observe().since;
        watch.set_osc(&[record(State::Idle)], 5);
        assert!(watch.observe().since > before);
        let observed = watch.observe();
        assert_eq!(observed.state, Some(State::Idle));
        watch.exit(3);
        let ended = watch.observe();
        assert_eq!(ended.exited, Some(3));
        assert!(ended.status > observed.status);
        assert_eq!(ended.since, observed.since);
    }

    #[test]
    fn wrapper_watches_ignore_osc_and_follow_hooks() {
        let watch = Watch::new(1, true);
        watch.set_osc(&[record(State::Blocked)], 5);
        assert_eq!(watch.observe().state, None);
        watch.set_hooks(Some(crate::codex::Activity::Approval), false);
        let observed = watch.observe();
        assert_eq!(observed.state, Some(State::Blocked));
        assert_eq!(observed.kind.as_deref(), Some("permission"));
        watch.set_hooks(Some(crate::codex::Activity::Idle), false);
        let idle = watch.observe().since;
        // A fast turn read only as idle still counts through its completion.
        watch.set_hooks(Some(crate::codex::Activity::Idle), false);
        assert_eq!(watch.observe().since, idle);
        watch.set_hooks(Some(crate::codex::Activity::Idle), true);
        assert!(watch.observe().since > idle);
        watch.set_hooks(Some(crate::codex::Activity::Stopped), false);
        assert_eq!(watch.observe().state, None);
        // Plain terminals never adopt hook activity.
        let plain = Watch::new(2, false);
        plain.set_hooks(Some(crate::codex::Activity::Working), false);
        assert_eq!(plain.observe().state, None);
    }

    #[test]
    fn representative_prefers_attention_states() {
        let records = [
            record(State::Idle),
            record(State::Blocked),
            record(State::Working),
        ];
        assert_eq!(representative(&records).unwrap().0, State::Blocked);
        assert_eq!(representative(&[]), None);
    }

    #[test]
    fn waiters_wake_on_changes_and_closure_without_polling() {
        let watch = Arc::new(Watch::new(1, false));
        let token = watch.token();
        let waiter = {
            let watch = watch.clone();
            std::thread::spawn(move || {
                watch.wait_until(Instant::now() + Duration::from_secs(5), |o| {
                    o.since > token.status && o.state == Some(State::Idle)
                })
            })
        };
        // An unchanged idle state that began before the token never satisfies it.
        std::thread::sleep(Duration::from_millis(50));
        watch.set_osc(&[record(State::Working)], 6);
        watch.output();
        watch.set_osc(&[record(State::Idle)], 7);
        let (observed, reached) = waiter.join().unwrap();
        assert!(reached);
        assert_eq!(observed.state, Some(State::Idle));

        let closing = {
            let watch = watch.clone();
            std::thread::spawn(move || {
                let started = Instant::now();
                let result =
                    watch.wait_until(Instant::now() + Duration::from_secs(30), |o| o.closed);
                (result, started.elapsed())
            })
        };
        std::thread::sleep(Duration::from_millis(50));
        watch.close();
        let ((observed, reached), elapsed) = closing.join().unwrap();
        assert!(reached && observed.closed);
        assert!(elapsed < Duration::from_secs(5));
    }

    #[test]
    fn deadline_returns_the_last_observation() {
        let watch = Watch::new(1, false);
        let (observed, reached) = watch
            .wait_until(Instant::now() + Duration::from_millis(20), |o| {
                o.exited.is_some()
            });
        assert!(!reached);
        assert_eq!(observed.state, None);
    }
}
