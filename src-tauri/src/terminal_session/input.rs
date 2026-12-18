//! Reorder concurrent desktop requests before entering the single PTY writer.
//! Each caller holds at most 8 KiB and waits outside the session registry.
use super::{mpsc, Arc, Condvar, Duration, Input, Mutex, TerminalSession};

pub(super) struct Window {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    generation: u64,
    next: u64,
    admitted: u8,
    failed: bool,
}

impl Window {
    pub(super) fn new() -> Self {
        Self {
            state: Mutex::new(State {
                generation: 1,
                next: 1,
                admitted: 0,
                failed: false,
            }),
            changed: Condvar::new(),
        }
    }

    pub(super) fn reset(&self, connected: bool) -> u64 {
        let mut state = self.state.lock().unwrap();
        *state = State {
            generation: state.generation + 1,
            next: 1,
            admitted: 0,
            failed: !connected,
        };
        self.changed.notify_all();
        state.generation
    }

    pub(super) fn current(&self, generation: u64) -> bool {
        let state = self.state.lock().unwrap();
        state.generation == generation && !state.failed
    }

    fn ordered(
        &self,
        generation: u64,
        seq: u64,
        write: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        if generation != state.generation || state.failed {
            return Err("Stale terminal input".into());
        }
        let offset = seq
            .checked_sub(state.next)
            .filter(|n| *n < 8)
            .ok_or("Input sequence outside the eight-write window")?;
        let bit = 1u8 << offset;
        if state.admitted & bit != 0 {
            return Err("Duplicate terminal input".into());
        }
        state.admitted |= bit;
        // A missing predecessor must never strand a worker or allow later
        // characters (especially Enter) to slip into a partial command.
        let (mut state, timeout) = self
            .changed
            .wait_timeout_while(state, Duration::from_secs(5), |s| {
                s.generation == generation && !s.failed && seq != s.next
            })
            .unwrap();
        if generation != state.generation || state.failed {
            return Err("Stale terminal input".into());
        }
        if timeout.timed_out() && seq != state.next {
            state.failed = true;
            self.changed.notify_all();
            return Err("Terminal input sequence timed out".into());
        }
        drop(state);
        let result = write();
        let mut state = self.state.lock().unwrap();
        if generation != state.generation || state.failed {
            return Err("Stale terminal input".into());
        }
        state.failed = result.is_err();
        state.admitted >>= 1;
        state.next += 1;
        self.changed.notify_all();
        result
    }
}

pub(crate) struct Batch {
    window: Arc<Window>,
    sender: mpsc::SyncSender<Input>,
    generation: u64,
    seq: u64,
    bytes: Vec<u8>,
}

impl TerminalSession {
    pub(crate) fn batch(&self, generation: u64, seq: u64, bytes: Vec<u8>) -> Result<Batch, String> {
        if bytes.is_empty() || bytes.len() > 8192 {
            return Err("Input must be 1..8192 bytes".into());
        }
        let sender = self
            .resources
            .0
            .lock()
            .unwrap()
            .input
            .clone()
            .ok_or("Terminal stopped")?;
        Ok(Batch {
            window: self.input_window.clone(),
            sender,
            generation,
            seq,
            bytes,
        })
    }
}

impl Batch {
    pub(crate) fn write(self) -> Result<u64, String> {
        let Self {
            window,
            sender,
            generation,
            seq,
            bytes,
        } = self;
        window.ordered(generation, seq, move || {
            let (done, completion) = mpsc::channel();
            sender
                .try_send(Input {
                    bytes,
                    generation: Some(generation),
                    enter: false,
                    done,
                })
                .map_err(|e| e.to_string())?;
            drop(sender);
            completion.recv().map_err(|e| e.to_string())?
        })?;
        // Completion of seq implies successful writes of every earlier batch.
        Ok(seq)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reversed_requests_cannot_overtake_or_survive_reset() {
        let window = Window::new();
        let output = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for seq in (1..=8).rev() {
                let (window, output) = (&window, &output);
                scope.spawn(move || {
                    window
                        .ordered(1, seq, || {
                            output.lock().unwrap().push(seq);
                            Ok(())
                        })
                        .unwrap()
                });
            }
        });
        assert_eq!(*output.lock().unwrap(), (1..=8).collect::<Vec<_>>());
        for seq in [0, 8, 17, u64::MAX] {
            assert!(window.ordered(1, seq, || panic!()).is_err());
        }
        let next = window.reset(true);
        assert!(window.ordered(1, 9, || panic!()).is_err());
        assert!(window.ordered(next, 1, || Err("closed".into())).is_err());
        assert!(window.ordered(next, 2, || panic!()).is_err());
    }
}
