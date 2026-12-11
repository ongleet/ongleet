//! Bounded, event-driven `tab wait` slices. The CLI repeats slices up to its
//! own timeout so a socket worker is never held for long.
use crate::control::protocol::RpcError;
use crate::terminal_session::program_status::State;
use crate::terminal_session::watch::{Observation, Token, Watch};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Keep half of the control workers available for ordinary commands.
pub const MAX_WAITS: usize = 4;
pub const MAX_SLICE: Duration = Duration::from_secs(20);
pub const MAX_PATTERN: usize = 1024;
/// Screen reads go through the frontend; bound their rate during heavy output.
const READ_INTERVAL: Duration = Duration::from_millis(250);
const MATCH_LIMIT: usize = 1024;

static ACTIVE: AtomicUsize = AtomicUsize::new(0);

pub struct Slot;
impl Slot {
    pub fn acquire() -> Result<Self, RpcError> {
        if ACTIVE.fetch_add(1, Ordering::AcqRel) >= MAX_WAITS {
            ACTIVE.fetch_sub(1, Ordering::AcqRel);
            return Err(RpcError::new(
                "busy",
                format!(
                    "At most {MAX_WAITS} tab waits may run concurrently; retry after one finishes"
                ),
            ));
        }
        Ok(Self)
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    State(StateName),
    Settled,
    Exited,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateName {
    Idle,
    Working,
    Done,
    Blocked,
    Error,
}

impl StateName {
    fn matches(self, state: &State) -> bool {
        matches!(
            (self, state),
            (Self::Idle, State::Idle)
                | (Self::Working, State::Working)
                | (Self::Done, State::Done)
                | (Self::Blocked, State::Blocked)
                | (Self::Error, State::Error)
        )
    }
}

pub fn parse_targets(values: &[String]) -> Result<Vec<Target>, RpcError> {
    let mut targets = Vec::new();
    for value in values {
        let target = match value.as_str() {
            "idle" => Target::State(StateName::Idle),
            "working" => Target::State(StateName::Working),
            "done" => Target::State(StateName::Done),
            "blocked" => Target::State(StateName::Blocked),
            "error" => Target::State(StateName::Error),
            "settled" => Target::Settled,
            "exited" => Target::Exited,
            _ => {
                return Err(RpcError::new(
                    "invalid_argument",
                    format!("Unknown wait state: {value}. Use idle, working, done, blocked, error, settled or exited"),
                ))
            }
        };
        if !targets.contains(&target) {
            targets.push(target);
        }
    }
    Ok(targets)
}

pub fn compile(pattern: &str) -> Result<regex::Regex, RpcError> {
    if pattern.is_empty() || pattern.len() > MAX_PATTERN {
        return Err(RpcError::new(
            "invalid_argument",
            format!("Output pattern must be 1 to {MAX_PATTERN} bytes"),
        ));
    }
    regex::RegexBuilder::new(pattern)
        .multi_line(true)
        .size_limit(1 << 20)
        .dfa_size_limit(1 << 20)
        .build()
        .map_err(|error| {
            RpcError::new(
                "invalid_argument",
                format!("Invalid output pattern: {error}"),
            )
        })
}

fn name(state: &State) -> &'static str {
    match state {
        State::Idle => "idle",
        State::Working => "working",
        State::Done => "done",
        State::Blocked => "blocked",
        State::Error => "error",
    }
}

pub struct Request<'a> {
    pub targets: &'a [Target],
    pub pattern: Option<&'a regex::Regex>,
    pub after: Option<Token>,
    pub deadline: Instant,
}

/// A status target must begin after `after`; without a token the current
/// state satisfies it. Exit is final for a runtime, so it needs no ordering.
fn reached(targets: &[Target], after: Option<Token>, o: &Observation) -> Option<&'static str> {
    let fresh = after.is_none_or(|token| o.since > token.status);
    for target in targets {
        match target {
            Target::Exited if o.exited.is_some() => return Some("exited"),
            Target::State(wanted)
                if fresh && o.state.as_ref().is_some_and(|s| wanted.matches(s)) =>
            {
                return o.state.as_ref().map(name)
            }
            Target::Settled
                if fresh
                    && o.state
                        .as_ref()
                        .is_some_and(|s| !matches!(s, State::Working)) =>
            {
                return o.state.as_ref().map(name)
            }
            _ => {}
        }
    }
    None
}

fn result(watch: &Watch, o: &Observation, reached: Option<&str>, matched: Option<String>) -> Value {
    json!({
        "reached": reached,
        "state": o.state.as_ref().map(name),
        "kind": o.kind,
        "exited": o.exited,
        "match": matched,
        "runtime": watch.runtime(),
        "token": Token { runtime: watch.runtime(), status: o.status, output: o.output }.to_string(),
    })
}

fn ended(o: &Observation) -> RpcError {
    match o.exited {
        _ if o.closed => RpcError::new(
            "terminal_ended",
            "Terminal was closed, restarted or released by application shutdown",
        ),
        Some(code) => RpcError::new(
            "terminal_ended",
            format!("Terminal exited with code {code} before the condition was reached"),
        ),
        None => unreachable!(),
    }
}

/// Lines from an interaction `state` reply:
/// `{"tab":…,"state":{"summary":…,"data":{"lines":[…]}},…}`.
pub fn screen_lines(reply: &Value) -> Option<Vec<String>> {
    reply
        .pointer("/state/data/lines")?
        .as_array()?
        .iter()
        .map(|line| line.as_str().map(str::to_owned))
        .collect()
}

/// Run one slice. `read_screen` returns recent Ghostty buffer lines and must
/// not be called while holding the registry lock.
pub fn run(
    watch: &Watch,
    request: Request,
    mut read_screen: impl FnMut() -> Result<Vec<String>, RpcError>,
) -> Result<Value, RpcError> {
    let wants_exit = request.targets.contains(&Target::Exited);
    let minimum_output = request.after.map(|token| token.output);
    let mut checked: Option<u64> = None;
    let mut next_read = Instant::now();
    let pending = |o: &Observation, checked: Option<u64>| {
        request.pattern.is_some()
            && checked != Some(o.output)
            && minimum_output.is_none_or(|minimum| o.output > minimum)
    };
    loop {
        let o = watch.observe();
        if let Some(state) = reached(request.targets, request.after, &o) {
            return Ok(result(watch, &o, Some(state), None));
        }
        let now = Instant::now();
        if pending(&o, checked) && now >= next_read {
            checked = Some(o.output);
            next_read = now + READ_INTERVAL;
            let lines = read_screen()?;
            let text = lines.join("\n");
            if let Some(found) = request.pattern.unwrap().find(&text) {
                let mut matched = found.as_str().to_string();
                if matched.len() > MATCH_LIMIT {
                    let mut end = MATCH_LIMIT;
                    while !matched.is_char_boundary(end) {
                        end -= 1;
                    }
                    matched.truncate(end);
                }
                return Ok(result(watch, &o, Some("output"), Some(matched)));
            }
            continue;
        }
        // Final output after exit is read once before reporting the exit.
        if o.closed || (o.exited.is_some() && !wants_exit && !pending(&o, checked)) {
            return Err(ended(&o));
        }
        if now >= request.deadline {
            return Ok(result(watch, &o, None, None));
        }
        let wake = if pending(&o, checked) {
            next_read.min(request.deadline)
        } else {
            request.deadline
        };
        watch.wait_until(wake, |current| {
            reached(request.targets, request.after, current).is_some()
                || current.closed
                || current.exited != o.exited
                || (current.output != o.output && pending(current, checked))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal_session::program_status::Record;
    use std::sync::{Arc, Mutex};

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

    fn targets(values: &[&str]) -> Vec<Target> {
        parse_targets(&values.iter().map(|v| v.to_string()).collect::<Vec<_>>()).unwrap()
    }

    fn soon(ms: u64) -> Instant {
        Instant::now() + Duration::from_millis(ms)
    }

    #[test]
    fn parse_rejects_unknown_states_and_bad_patterns() {
        assert!(parse_targets(&["finished".into()]).is_err());
        assert_eq!(targets(&["idle", "idle", "exited"]).len(), 2);
        assert!(compile("").is_err());
        assert!(compile("(").is_err());
        assert!(compile(&"a".repeat(MAX_PATTERN + 1)).is_err());
        assert!(
            compile("(?:a{1000}){1000}").is_err(),
            "size limit must apply"
        );
        assert!(compile("^ready$").unwrap().is_match("x\nready\ny"));
    }

    #[test]
    fn a_token_ignores_the_idle_state_that_preceded_input() {
        let watch = Arc::new(Watch::new(7, false));
        watch.set_osc(&[record(State::Idle)], 1);
        let token = watch.token();
        let until = targets(&["idle"]);
        // Without a token the current idle state is enough.
        let value = run(
            &watch,
            Request {
                targets: &until,
                pattern: None,
                after: None,
                deadline: soon(10),
            },
            || unreachable!(),
        )
        .unwrap();
        assert_eq!(value["reached"], "idle");
        // With the token, idle must start again after the input.
        let value = run(
            &watch,
            Request {
                targets: &until,
                pattern: None,
                after: Some(token),
                deadline: soon(30),
            },
            || unreachable!(),
        )
        .unwrap();
        assert_eq!(
            value["reached"],
            Value::Null,
            "slice expires without a change"
        );
        let agent = {
            let watch = watch.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(30));
                watch.set_osc(&[record(State::Working)], 2);
                std::thread::sleep(Duration::from_millis(30));
                watch.set_osc(&[record(State::Idle)], 3);
            })
        };
        let value = run(
            &watch,
            Request {
                targets: &until,
                pattern: None,
                after: Some(token),
                deadline: soon(5000),
            },
            || unreachable!(),
        )
        .unwrap();
        agent.join().unwrap();
        assert_eq!(value["reached"], "idle");
        assert_eq!(value["runtime"], 7);
        let next = Token::parse(value["token"].as_str().unwrap()).unwrap();
        assert!(next.status > token.status);
    }

    #[test]
    fn settled_includes_blocked_and_reports_its_kind() {
        let watch = Watch::new(1, true);
        let token = watch.token();
        watch.set_hooks(Some(crate::codex::Activity::Working), false);
        watch.set_hooks(Some(crate::codex::Activity::Question), false);
        let until = targets(&["settled"]);
        let value = run(
            &watch,
            Request {
                targets: &until,
                pattern: None,
                after: Some(token),
                deadline: soon(10),
            },
            || unreachable!(),
        )
        .unwrap();
        assert_eq!(value["reached"], "blocked");
        assert_eq!(value["kind"], "question");
    }

    #[test]
    fn exit_and_closure_end_waits_unless_exit_was_requested() {
        let watch = Watch::new(1, false);
        watch.exit(4);
        let error = run(
            &watch,
            Request {
                targets: &targets(&["idle"]),
                pattern: None,
                after: None,
                deadline: soon(5000),
            },
            || unreachable!(),
        )
        .unwrap_err();
        assert_eq!(error.code, "terminal_ended");
        assert!(error.message.contains("code 4"));
        let value = run(
            &watch,
            Request {
                targets: &targets(&["exited"]),
                pattern: None,
                after: None,
                deadline: soon(10),
            },
            || unreachable!(),
        )
        .unwrap();
        assert_eq!(value["reached"], "exited");
        assert_eq!(value["exited"], 4);

        let watch = Arc::new(Watch::new(2, false));
        let closer = {
            let watch = watch.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(30));
                watch.close();
            })
        };
        let started = Instant::now();
        let error = run(
            &watch,
            Request {
                targets: &targets(&["exited"]),
                pattern: None,
                after: None,
                deadline: soon(10_000),
            },
            || unreachable!(),
        )
        .unwrap_err();
        closer.join().unwrap();
        assert_eq!(error.code, "terminal_ended");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn output_reads_are_driven_by_acknowledged_output_and_throttled() {
        let watch = Arc::new(Watch::new(1, false));
        let token = watch.token();
        let pattern = compile(r"tests: \d+ passed").unwrap();
        let reads = Arc::new(Mutex::new(0));
        let screen = Arc::new(Mutex::new(vec!["old: 3 passed".to_string()]));
        let writer = {
            let (watch, screen) = (watch.clone(), screen.clone());
            std::thread::spawn(move || {
                for step in 0..5 {
                    std::thread::sleep(Duration::from_millis(40));
                    screen.lock().unwrap().push(format!("running {step}"));
                    watch.output();
                }
                screen.lock().unwrap().push("tests: 12 passed".into());
                watch.output();
            })
        };
        let value = run(
            &watch,
            Request {
                targets: &[],
                pattern: Some(&pattern),
                after: Some(token),
                deadline: soon(5000),
            },
            || {
                *reads.lock().unwrap() += 1;
                Ok(screen.lock().unwrap().clone())
            },
        )
        .unwrap();
        writer.join().unwrap();
        assert_eq!(value["reached"], "output");
        assert_eq!(value["match"], "tests: 12 passed");
        // Six output events over ~200 ms allow at most two throttled reads plus a final one.
        assert!(
            *reads.lock().unwrap() <= 3,
            "reads: {}",
            reads.lock().unwrap()
        );

        // Without new output after the token, an old screen is never read.
        let value = run(
            &watch,
            Request {
                targets: &[],
                pattern: Some(&pattern),
                after: Some(watch.token()),
                deadline: soon(30),
            },
            || unreachable!(),
        )
        .unwrap();
        assert_eq!(value["reached"], Value::Null);
        // Without a token the current screen is checked immediately.
        let value = run(
            &watch,
            Request {
                targets: &[],
                pattern: Some(&pattern),
                after: None,
                deadline: soon(30),
            },
            || Ok(vec!["tests: 1 passed".into()]),
        )
        .unwrap();
        assert_eq!(value["reached"], "output");
    }

    #[test]
    fn final_output_is_checked_once_before_reporting_exit() {
        let watch = Watch::new(1, false);
        let token = watch.token();
        watch.output();
        watch.exit(0);
        let pattern = compile("done").unwrap();
        let value = run(
            &watch,
            Request {
                targets: &[],
                pattern: Some(&pattern),
                after: Some(token),
                deadline: soon(5000),
            },
            || Ok(vec!["all done".into()]),
        )
        .unwrap();
        assert_eq!(value["reached"], "output");
        let error = run(
            &watch,
            Request {
                targets: &[],
                pattern: Some(&pattern),
                after: Some(token),
                deadline: soon(5000),
            },
            || Ok(vec!["nothing".into()]),
        )
        .unwrap_err();
        assert_eq!(error.code, "terminal_ended");
    }

    #[test]
    fn screen_lines_follow_the_interaction_reply_shape() {
        let reply = json!({"tab": {"id": 1}, "state": {"summary": "Terminal running",
            "data": {"lines": ["a", "b"], "status": {"state": "running"}}}, "responseMs": 3});
        assert_eq!(screen_lines(&reply), Some(vec!["a".into(), "b".into()]));
        assert_eq!(screen_lines(&json!({"data": {"lines": ["a"]}})), None);
        assert_eq!(
            screen_lines(&json!({"state": {"data": {"lines": [1]}}})),
            None
        );
    }

    #[test]
    fn slots_bound_concurrent_waits() {
        let slots: Vec<_> = (0..MAX_WAITS).map(|_| Slot::acquire().unwrap()).collect();
        assert_eq!(Slot::acquire().err().unwrap().code, "busy");
        drop(slots);
        Slot::acquire().unwrap();
    }
}
