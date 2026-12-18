mod input;
#[cfg(feature = "native-vt")]
mod native;
pub mod program_status;
pub mod watch;
use crate::system::{Cancellation, TerminalControl, TerminalService};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    sync::{mpsc, Arc, Condvar, Mutex},
    time::Duration,
};

pub struct Channel<T> {
    send: Box<dyn Fn(T) -> Result<(), String> + Send + Sync>,
    window: u64,
}
impl<T> Channel<T> {
    pub fn new(send: impl Fn(T) -> Result<(), String> + Send + Sync + 'static) -> Self {
        Self {
            send: Box::new(send),
            window: 1,
        }
    }
    pub fn windowed(mut self) -> Self {
        self.window = 8;
        self
    }
    fn send(&self, event: T) -> Result<(), String> {
        (self.send)(event)
    }
}

pub(crate) const CHUNK: usize = 16 * 1024;
const REPLAY_LIMIT: usize = 4 * 1024 * 1024;

pub use crate::system::Launch;

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Output {
    Data { seq: u64, bytes: Vec<u8> },
    Size { seq: u64, cols: u16, rows: u16 },
    Ready { seq: u64 },
    Exit { code: u32 },
    Eof,
    ProgramStatus,
    InputPrivacy { private: bool },
    Error { message: String },
}

#[derive(Clone, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Status {
    Running,
    Exited { code: u32 },
}

#[derive(Clone)]
enum Record {
    Data(Vec<u8>),
    Size(u16, u16),
    Ready,
}

impl Record {
    fn cost(&self) -> usize {
        32 + match self {
            Self::Data(bytes) => bytes.len(),
            _ => 0,
        }
    }
}

#[derive(Default)]
struct Flow {
    sent: u64,
    acked: u64,
    // Bit zero represents acked + 1. Workers may complete out of order.
    receipts: u8,
    closed: bool,
    output: Option<Channel<Output>>,
    private_input: bool,
    journal: Vec<Record>,
    journal_bytes: usize,
    incomplete: bool,
    pending: VecDeque<Record>,
    ended: bool,
    draining: bool,
    exit_code: Option<u32>,
}

impl Flow {
    fn record(&mut self, record: Record) {
        if self.incomplete {
            return;
        }
        // Preserve the live stream, but avoid one network acknowledgement
        // per historical keystroke. A resize always starts a new run.
        if let (Some(Record::Data(tail)), Record::Data(bytes)) = (self.journal.last_mut(), &record)
        {
            if tail.len() + bytes.len() <= CHUNK && self.journal_bytes + bytes.len() <= REPLAY_LIMIT
            {
                tail.extend_from_slice(bytes);
                self.journal_bytes += bytes.len();
                return;
            }
        }
        if self.journal_bytes + record.cost() > REPLAY_LIMIT {
            self.journal.clear();
            self.journal_bytes = 0;
            self.incomplete = true;
        } else {
            self.journal_bytes += record.cost();
            self.journal.push(record);
        }
    }

    fn full(&self) -> bool {
        self.sent - self.acked >= self.output.as_ref().map_or(1, |out| out.window)
    }

    fn acknowledge(&mut self, seq: u64) -> Result<(), String> {
        if seq <= self.acked || seq > self.sent {
            return Err("Unexpected output acknowledgement".into());
        }
        let bit = 1u8 << (seq - self.acked - 1);
        if self.receipts & bit != 0 {
            return Err("Duplicate output acknowledgement".into());
        }
        self.receipts |= bit;
        while self.receipts & 1 != 0 {
            self.acked += 1;
            self.receipts >>= 1;
        }
        Ok(())
    }

    fn dispatch(&mut self) {
        if self.closed {
            return;
        }
        while !self.full() {
            let Some(record) = self.pending.pop_front() else {
                break;
            };
            self.sent += 1;
            let seq = self.sent;
            let event = match record {
                Record::Data(bytes) => Output::Data { seq, bytes },
                Record::Size(cols, rows) => Output::Size { seq, cols, rows },
                Record::Ready => Output::Ready { seq },
            };
            if let Some(output) = &self.output {
                let _ = output.send(event);
            }
        }
        if self.ended && self.acked == self.sent {
            if let Some(output) = &self.output {
                let _ = output.send(Output::Eof);
            }
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub input_generation: u64,
    pub id: u64,
    pub cols: u16,
    pub rows: u16,
    pub replay: bool,
}

struct Input {
    generation: Option<u64>,
    bytes: Vec<u8>,
    enter: bool,
    done: mpsc::Sender<Result<(), String>>,
}

// Coordinate workers and attachments; the system backend owns native resources.
// Replay data is bounded and in-memory only; no terminal daemon is involved.
struct Resources {
    input: Option<mpsc::SyncSender<Input>>,
    status: Status,
    completed: bool,
    cleanup_error: Option<String>,
}

pub struct TerminalSession {
    pub id: u64,
    #[cfg(feature = "native-vt")]
    pub(crate) engine: Option<native::Worker>,
    pub previous_history: String,
    pub program_status: Arc<Mutex<program_status::Status>>,
    pub watch: Arc<watch::Watch>,
    initial_cols: u16,
    initial_rows: u16,
    input_window: Arc<input::Window>,
    resources: Arc<(Mutex<Resources>, Condvar)>,
    control: Arc<dyn TerminalControl>,
    cancel_input: Arc<dyn Cancellation>,
    cancel_read: Arc<dyn Cancellation>,
    flow: Arc<(Mutex<Flow>, Condvar)>,
    closed: Arc<std::sync::atomic::AtomicBool>,
}

impl TerminalSession {
    #[cfg(test)]
    pub fn spawn(id: u64, launch: Launch, output: Channel<Output>) -> Result<Self, String> {
        let services = crate::system::services();
        Self::spawn_with(
            services.terminal.as_ref(),
            services.paths.as_ref(),
            id,
            launch,
            output,
        )
    }

    pub fn spawn_with(
        service: &dyn TerminalService,
        paths: &dyn crate::system::SystemPaths,
        id: u64,
        mut launch: Launch,
        output: Channel<Output>,
    ) -> Result<Self, String> {
        if !std::path::Path::new(&launch.cwd).is_dir() {
            return Err("Working directory must be an existing directory".into());
        }
        if launch.cols < 2 || launch.rows == 0 || launch.cols > 1000 || launch.rows > 1000 {
            return Err("Invalid terminal dimensions".into());
        }
        let executable = launch
            .executable
            .get_or_insert_with(|| paths.default_shell());
        if executable.is_empty() {
            return Err("Executable cannot be empty".into());
        }
        let drain_timeout = service.post_exit_drain_timeout();
        crate::diagnostics::record(format_args!(
            "terminal containment={:?} post_exit_drain_timeout={drain_timeout:?}",
            service.cleanup_guarantee(),
        ));
        let cols = launch.cols;
        let rows = launch.rows;
        #[cfg(feature = "native-vt")]
        let engine = match std::env::var("ONGLEET_TERMINAL_ENGINE").as_deref() {
            Ok("server") => Some(native::Worker::start(cols, rows)?),
            _ => None,
        };
        let crate::system::TerminalIo {
            mut reader,
            mut writer,
            cancel_input,
            cancel_read,
            control,
            wait,
        } = service.spawn(launch)?;
        let flow = Arc::new((
            Mutex::new(Flow {
                output: Some(output),
                ..Default::default()
            }),
            Condvar::new(),
        ));
        let input_window = Arc::new(input::Window::new());
        let writer_window = input_window.clone();
        let writer_cancel = cancel_input.clone();
        let (input, pending_input) = mpsc::sync_channel::<Input>(1);
        let writer_thread = std::thread::spawn(move || {
            while let Ok(request) = pending_input.recv() {
                let started = crate::diagnostics::enabled().then(std::time::Instant::now);
                let result = (|| {
                    let mut bytes = request.bytes.as_slice();
                    let mut submit = request.enter;
                    loop {
                        if bytes.is_empty() {
                            if !submit {
                                break;
                            }
                            // Agent TUIs detect rapid input as paste. Let that
                            // window expire before sending the submission key.
                            // Enter may arrive in a separate CLI request after
                            // the text. Empty submissions need the same pause.
                            std::thread::sleep(Duration::from_millis(500));
                            submit = false;
                            bytes = b"\r";
                        }
                        if request
                            .generation
                            .is_some_and(|generation| !writer_window.current(generation))
                        {
                            return Err("Stale terminal input".into());
                        }
                        if writer_cancel.is_cancelled() {
                            return Err("Terminal has exited".into());
                        }
                        match writer.write(bytes) {
                            Ok(0) => return Err("PTY input closed".into()),
                            Ok(n) => bytes = &bytes[n..],
                            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                                if !writer.wait()? {
                                    return Err("Terminal has exited".into());
                                }
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                            Err(error) => return Err(error.to_string()),
                        }
                    }
                    Ok(())
                })();
                if let Some(started) = started {
                    crate::diagnostics::record(format_args!(
                        "terminal={id} write_us={} success={}",
                        started.elapsed().as_micros(),
                        result.is_ok()
                    ));
                }
                let _ = request.done.send(result);
            }
        });
        let drain_done = Arc::new((Mutex::new(false), Condvar::new()));
        let reader_done = drain_done.clone();
        let reader_flow = flow.clone();
        let program_status = Arc::new(Mutex::new(program_status::Status::default()));
        let reader_status = program_status.clone();
        let watch = Arc::new(watch::Watch::new(id, false));
        let reader_watch = watch.clone();
        let reaper_watch = watch.clone();
        let status_input = input.clone();
        #[cfg(feature = "native-vt")]
        let reader_engine = engine.clone();
        let reader_thread = std::thread::spawn(move || {
            let mut drained = 0usize;
            let (lock, changed) = &*reader_flow;
            let mut bytes = [0u8; CHUNK];
            loop {
                // Reading waits for frontend consumption, including replay.
                let mut state = lock.lock().unwrap();
                while !state.closed
                    && !state.draining
                    && (state.full() || !state.pending.is_empty())
                {
                    state = changed.wait(state).unwrap();
                }
                if state.closed {
                    break;
                }
                drop(state);
                match reader.read(&mut bytes) {
                    Ok(0) => {
                        let mut state = lock.lock().unwrap();
                        state.ended = true;
                        state.dispatch();
                        break;
                    }
                    Ok(n) => {
                        let (status_changed, reply) = {
                            let mut status = reader_status.lock().unwrap();
                            let result = status.feed(&bytes[..n]);
                            if result.0 {
                                reader_watch.set_osc(&status.records(), status.transitions);
                            }
                            result
                        };
                        if let Some(bytes) = reply {
                            // Capability replies share the bounded writer; never block
                            // output ACKs or shutdown when input is saturated.
                            let (done, _) = mpsc::channel();
                            let _ = status_input.try_send(Input {
                                generation: None,
                                bytes,
                                enter: false,
                                done,
                            });
                        }
                        let mut state = lock.lock().unwrap();
                        if state.closed {
                            break;
                        }
                        // Live metadata only. Never replay a historical password prompt's mode.
                        let private = reader.private_input();
                        if private != state.private_input {
                            state.private_input = private;
                            if let Some(output) = &state.output {
                                let _ = output.send(Output::InputPrivacy { private });
                            }
                        }
                        if state.draining {
                            drained += n;
                            if drained > 1024 * 1024 {
                                if let Some(output) = &state.output {
                                    let _ = output.send(Output::Error { message: "Post-exit output exceeded the 1 MiB drain limit; remaining output was discarded".into() });
                                }
                                state.ended = true;
                                state.dispatch();
                                break;
                            }
                        }
                        if status_changed {
                            if let Some(output) = &state.output {
                                let _ = output.send(Output::ProgramStatus);
                            }
                        }
                        #[cfg(feature = "native-vt")]
                        if let Some(engine) = &reader_engine {
                            let started =
                                crate::diagnostics::enabled().then(std::time::Instant::now);
                            match engine.feed(bytes[..n].to_vec()) {
                                Ok(reply) => {
                                    // Attached v1 clients answer queries themselves.
                                    // During replay they suppress all query responses.
                                    if state.output.is_none() && !reply.is_empty() {
                                        let (done, _) = mpsc::channel();
                                        let _ = status_input.try_send(Input {
                                            generation: None,
                                            bytes: reply,
                                            enter: false,
                                            done,
                                        });
                                    }
                                    if state.output.is_none() {
                                        reader_watch.output();
                                    }
                                }
                                Err(message) => {
                                    if let Some(output) = &state.output {
                                        let _ = output.send(Output::Error { message });
                                    }
                                    state.ended = true;
                                    state.dispatch();
                                    break;
                                }
                            }
                            if let Some(started) = started {
                                crate::diagnostics::record(format_args!(
                                    "terminal={id} emulate_us={} bytes={n}",
                                    started.elapsed().as_micros()
                                ));
                            }
                        }
                        let record = Record::Data(bytes[..n].to_vec());
                        state.record(record.clone());
                        if state.output.is_some() {
                            state.pending.push_back(record);
                        }
                        state.dispatch();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        match reader.wait() {
                            Ok(true) => {}
                            Ok(false) => break,
                            Err(message) => {
                                let mut state = lock.lock().unwrap();
                                state.ended = true;
                                if let Some(output) = &state.output {
                                    let _ = output.send(Output::Error { message });
                                }
                                state.dispatch();
                                break;
                            }
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => {
                        let mut state = lock.lock().unwrap();
                        state.ended = true;
                        if let Some(output) = &state.output {
                            let _ = output.send(Output::Error {
                                message: e.to_string(),
                            });
                        }
                        state.dispatch();
                        break;
                    }
                }
            }
            let status_changed = {
                let mut status = reader_status.lock().unwrap();
                let changed = status.exit();
                if changed {
                    reader_watch.set_osc(&status.records(), status.transitions);
                }
                changed
            };
            if status_changed {
                if let Some(output) = &reader_flow.0.lock().unwrap().output {
                    let _ = output.send(Output::ProgramStatus);
                }
            }
            // Drop this sender before the reaper joins the writer.
            drop(status_input);
            *reader_done.0.lock().unwrap() = true;
            reader_done.1.notify_all();
        });
        let resources = Arc::new((
            Mutex::new(Resources {
                input: Some(input),
                status: Status::Running,
                completed: false,
                cleanup_error: None,
            }),
            Condvar::new(),
        ));
        let reaper_resources = resources.clone();
        let reaper_control = control.clone();
        let reaper_flow = flow.clone();
        let reaper_cancel = cancel_input.clone();
        let reaper_read_cancel = cancel_read.clone();
        std::thread::spawn(move || {
            // The dedicated reaper waits for process exit. Stopping the terminal
            // wakes it without periodic status checks.
            let exit = wait.wait();
            // Output drainage is independent of process containment guarantees.
            let drain_timer = drain_timeout.map(|timeout| {
                let done = drain_done.clone();
                let cancel = reaper_read_cancel.clone();
                let flow = reaper_flow.clone();
                std::thread::spawn(move || {
                    let (finished, _) = done.1.wait_timeout_while(done.0.lock().unwrap(), timeout, |done| !*done).unwrap();
                    if !*finished {
                        let mut state = flow.0.lock().unwrap();
                        if let Some(output) = &state.output {
                            let _ = output.send(Output::Error { message: "Post-exit output exceeded the drain deadline; remaining output was discarded".into() });
                        }
                        state.ended = true;
                        if let Some(output) = &state.output { let _ = output.send(Output::Eof); }
                        state.closed = true;
                        cancel.cancel();
                        flow.1.notify_all();
                    }
                })
            });
            let cleanup = reaper_control.stop();
            reaper_cancel.cancel();
            let code = exit.as_ref().copied().unwrap_or(1);
            {
                let mut resources = reaper_resources.0.lock().unwrap();
                resources.status = Status::Exited { code };
                resources.input.take();
                reaper_control.release();
            }
            reaper_watch.exit(code);
            {
                let mut flow = reaper_flow.0.lock().unwrap();
                flow.draining = true;
                flow.exit_code = Some(code);
                if let Some(output) = &flow.output {
                    // A control notification bypasses data ACKs: exit status must
                    // arrive even when a frontend is still consuming output.
                    let _ = output.send(Output::Exit { code });
                }
                if let Err(error) = &cleanup {
                    if let Some(output) = &flow.output {
                        let _ = output.send(Output::Error {
                            message: format!("Terminal process cleanup failed: {error}"),
                        });
                    }
                    flow.closed = true;
                    reaper_read_cancel.cancel();
                }
                reaper_flow.1.notify_all();
            }
            let _ = reader_thread.join();
            let _ = writer_thread.join();
            *drain_done.0.lock().unwrap() = true;
            drain_done.1.notify_all();
            if let Some(timer) = drain_timer {
                let _ = timer.join();
            }
            let mut resources = reaper_resources.0.lock().unwrap();
            resources.cleanup_error = cleanup.err().or_else(|| exit.err());
            resources.completed = true;
            reaper_resources.1.notify_all();
        });
        Ok(Self {
            id,
            #[cfg(feature = "native-vt")]
            engine,
            input_window,
            previous_history: String::new(),
            program_status,
            watch,
            initial_cols: cols,
            initial_rows: rows,
            resources,
            control,
            cancel_input,
            cancel_read,
            flow,
            closed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        })
    }

    pub fn disconnect(&self) {
        let (lock, changed) = &*self.flow;
        let mut flow = lock.lock().unwrap();
        self.input_window.reset(false);
        flow.output = None;
        flow.pending.clear();
        flow.acked = flow.sent;
        flow.receipts = 0;
        changed.notify_all();
    }

    pub fn attach(&self, output: Channel<Output>) -> Result<Attachment, String> {
        let (lock, changed) = &*self.flow;
        let mut flow = lock.lock().map_err(|e| e.to_string())?;
        if flow.closed {
            return Err("Terminal is stopped".into());
        }
        let mut restored = None::<(u16, u16, Vec<u8>)>;
        #[cfg(feature = "native-vt")]
        if flow.incomplete {
            if let Some(engine) = &self.engine {
                let image = engine.restore()?;
                restored = Some((image.cols, image.rows, image.bytes));
            }
        }
        if flow.private_input {
            output.send(Output::InputPrivacy { private: true })?;
        }
        flow.output = Some(output);
        if !self.program_status.lock().unwrap().records().is_empty() {
            let _ = flow.output.as_ref().unwrap().send(Output::ProgramStatus);
        }
        // Sequence numbers never reset: an old frontend cannot ACK replay data.
        flow.acked = flow.sent;
        flow.receipts = 0;
        flow.pending = flow.journal.clone().into();
        if let Some((cols, rows, bytes)) = restored.take() {
            flow.pending.push_back(Record::Size(cols, rows));
            flow.pending
                .extend(bytes.chunks(CHUNK).map(|part| Record::Data(part.to_vec())));
        } else if flow.incomplete {
            let _ = flow.output.as_ref().unwrap().send(Output::Error {
                message: "Previous terminal screen unavailable: the 4 MiB reload replay limit was exceeded. The terminal session is retained; only new output is shown.".into(),
            });
        }
        if let Some(code) = flow.exit_code {
            let _ = flow.output.as_ref().unwrap().send(Output::Exit { code });
        }
        flow.pending.push_back(Record::Ready);
        flow.dispatch();
        changed.notify_all();
        Ok(Attachment {
            input_generation: self.input_window.reset(true),
            id: self.id,
            cols: self.initial_cols,
            rows: self.initial_rows,
            replay: true,
        })
    }

    pub fn acknowledge(&self, seq: u64) -> Result<(), String> {
        let (lock, changed) = &*self.flow;
        let mut flow = lock.lock().unwrap();
        flow.acknowledge(seq)?;
        flow.dispatch();
        changed.notify_all();
        drop(flow);
        // ACK follows synchronous Ghostty parsing: screen reads now include it.
        self.watch.output();
        Ok(())
    }

    pub fn queue_input(
        &self,
        bytes: Vec<u8>,
    ) -> Result<mpsc::Receiver<Result<(), String>>, String> {
        self.queue_text(bytes, false)
    }

    pub fn queue_text(
        &self,
        bytes: Vec<u8>,
        enter: bool,
    ) -> Result<mpsc::Receiver<Result<(), String>>, String> {
        if bytes.len() + usize::from(enter) > 8192 {
            return Err("Input chunk exceeds 8 KiB".into());
        }
        let (done, result) = mpsc::channel();
        self.resources
            .0
            .lock()
            .map_err(|e| e.to_string())?
            .input
            .as_ref()
            .ok_or("Terminal is stopped")?
            .try_send(Input {
                generation: None,
                bytes,
                enter,
                done,
            })
            .map_err(|e| e.to_string())?;
        Ok(result)
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        if cols < 2 || rows == 0 || cols > 1000 || rows > 1000 {
            return Err("Terminal dimensions must be 2..1000 columns and 1..1000 rows".into());
        }
        let mut flow = self.flow.0.lock().map_err(|e| e.to_string())?;
        self.control.resize(cols, rows)?;
        #[cfg(feature = "native-vt")]
        if let Some(engine) = &self.engine {
            engine.resize(cols, rows)?;
            if flow.output.is_none() {
                self.watch.output();
            }
        }
        flow.record(Record::Size(cols, rows));
        Ok(())
    }

    pub fn status(&self) -> Result<Status, String> {
        Ok(self
            .resources
            .0
            .lock()
            .map_err(|e| e.to_string())?
            .status
            .clone())
    }

    /// Owned worker controls allow cleanup to wait outside the registry mutex.
    pub(crate) fn close_task(&self) -> TerminalClose {
        TerminalClose {
            input_window: self.input_window.clone(),
            resources: self.resources.clone(),
            control: self.control.clone(),
            cancel_input: self.cancel_input.clone(),
            cancel_read: self.cancel_read.clone(),
            flow: self.flow.clone(),
            closed: self.closed.clone(),
            watch: self.watch.clone(),
        }
    }

    pub fn close(&mut self) -> Result<(), String> {
        self.close_task().execute()
    }
}

/// Does not own the terminal definition; dropping an unexecuted task has no effect.
/// Registry reservations serialize explicit close operations for one runtime.
pub(crate) struct TerminalClose {
    input_window: Arc<input::Window>,
    resources: Arc<(Mutex<Resources>, Condvar)>,
    control: Arc<dyn TerminalControl>,
    cancel_input: Arc<dyn Cancellation>,
    cancel_read: Arc<dyn Cancellation>,
    flow: Arc<(Mutex<Flow>, Condvar)>,
    closed: Arc<std::sync::atomic::AtomicBool>,
    watch: Arc<watch::Watch>,
}
impl TerminalClose {
    pub(crate) fn execute(&self) -> Result<(), String> {
        if self.closed.load(std::sync::atomic::Ordering::Acquire) {
            return Ok(());
        }
        self.input_window.reset(false);
        self.control.stop()?;
        self.cancel_input.cancel();
        self.cancel_read.cancel();
        self.flow.0.lock().unwrap().closed = true;
        self.flow.1.notify_all();
        self.watch.close();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut resources = self.resources.0.lock().map_err(|e| e.to_string())?;
        while !resources.completed {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Err("Timed out releasing terminal workers".into());
            }
            resources = self
                .resources
                .1
                .wait_timeout(resources, remaining)
                .map_err(|e| e.to_string())?
                .0;
        }
        if let Some(error) = &resources.cleanup_error {
            return Err(error.clone());
        }
        self.closed
            .store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod portable_tests;
