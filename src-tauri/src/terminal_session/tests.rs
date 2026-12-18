#![cfg(target_os = "linux")]

use super::*;
use std::collections::BTreeMap;
use std::time::Instant;

fn launch(script: &str) -> Launch {
    Launch {
        executable: Some("/usr/bin/python3".into()),
        args: vec!["-u".into(), "-c".into(), script.into()],
        cwd: "/tmp".into(),
        env: BTreeMap::from([("PROTOTYPE_TEST".into(), "explicit-override".into())]),
        cols: 80,
        rows: 24,
    }
}

fn channel() -> (Channel<Output>, mpsc::Receiver<Output>) {
    let (send, receive) = mpsc::channel();
    let channel = Channel::new(move |event| send.send(event).map_err(|e| e.to_string()));
    (channel, receive)
}

fn drain(session: &TerminalSession, receive: &mpsc::Receiver<Output>) -> Vec<u8> {
    let mut result = Vec::new();
    loop {
        match receive
            .recv_timeout(Duration::from_secs(5))
            .expect("PTY stalled")
        {
            Output::Data { seq, bytes } => {
                result.extend(bytes);
                session.acknowledge(seq).unwrap();
            }
            Output::Size { seq, .. } | Output::Ready { seq } => session.acknowledge(seq).unwrap(),
            Output::Exit { .. } | Output::ProgramStatus | Output::InputPrivacy { .. } => {}
            Output::Eof => return result,
            Output::Error { message } => panic!("PTY read failed: {message}"),
        }
    }
}

#[test]
fn pty_preserves_bytes_environment_and_exit_code() {
    let (output, receive) = channel();
    let mut session = TerminalSession::spawn(1, launch(
            "import os,sys; assert os.isatty(0); assert os.getcwd() == '/tmp'; assert os.environ['PROTOTYPE_TEST'] == 'explicit-override'; [os.write(1,bytes([b])) for b in 'café λ 🙂'.encode()]; sys.exit(7)"
        ), output).unwrap();
    let bytes = drain(&session, &receive);
    assert_eq!(bytes, "café λ 🙂".as_bytes());
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Status::Exited { code } = session.status().unwrap() {
            assert_eq!(code, 7);
            break;
        }
        assert!(Instant::now() < deadline, "Child did not exit");
        std::thread::sleep(Duration::from_millis(10));
    }
    session.close().unwrap();
    session.close().unwrap(); // Resource cleanup is idempotent.
}

#[test]
fn reload_replays_pending_bytes_and_resizes_then_resumes_same_pty() {
    let (old_output, old_receive) = channel();
    let mut session = TerminalSession::spawn(20, launch(
            "import os,time; os.write(1,'before café 日本語 🙂'.encode()); input(); os.write(1,b'after-reload'); time.sleep(60)"
        ), old_output).unwrap();
    let Output::Data {
        seq: old_seq,
        bytes: original,
    } = old_receive.recv_timeout(Duration::from_secs(5)).unwrap()
    else {
        panic!("Expected initial output")
    };
    session.resize(103, 31).unwrap();
    let (new_output, new_receive) = channel();
    let attached = session.attach(new_output).unwrap();
    assert_eq!(
        (attached.id, attached.cols, attached.rows, attached.replay),
        (20, 80, 24, true)
    );
    assert!(
        session.acknowledge(old_seq).is_err(),
        "Old frontend released new attachment's pending data"
    );
    let mut replayed = Vec::new();
    let mut resized = false;
    loop {
        let event = new_receive.recv_timeout(Duration::from_secs(5)).unwrap();
        let (seq, ready) = match event {
            Output::Data { seq, bytes } => {
                replayed.extend(bytes);
                (seq, false)
            }
            Output::Size { seq, cols, rows } => {
                assert_eq!((cols, rows), (103, 31));
                resized = true;
                (seq, false)
            }
            Output::Ready { seq } => (seq, true),
            _ => panic!("Unexpected replay event"),
        };
        assert!(
            new_receive.recv_timeout(Duration::from_millis(25)).is_err(),
            "Replay bypassed ACK backpressure"
        );
        session.acknowledge(seq).unwrap();
        if ready {
            break;
        }
    }
    assert_eq!(replayed, original);
    assert!(resized);
    session
        .queue_input(b"\n".to_vec())
        .unwrap()
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    let mut live = Vec::new();
    while !live
        .windows(b"after-reload".len())
        .any(|bytes| bytes == b"after-reload")
    {
        let Output::Data { seq, bytes } = new_receive.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("Expected live output")
        };
        live.extend(bytes);
        session.acknowledge(seq).unwrap();
    }
    assert!(matches!(session.status().unwrap(), Status::Running));
    session.close().unwrap();
}

#[test]
fn reload_replays_acknowledged_output_after_process_exit() {
    let (output, receive) = channel();
    let mut session = TerminalSession::spawn(
        21,
        launch("import os; os.write(1,'finished café 🙂'.encode())"),
        output,
    )
    .unwrap();
    let original = drain(&session, &receive);
    let (output, receive) = channel();
    session.attach(output).unwrap();
    let mut replayed = Vec::new();
    let mut ready = false;
    loop {
        match receive.recv_timeout(Duration::from_secs(5)).unwrap() {
            Output::Data { seq, bytes } => {
                replayed.extend(bytes);
                session.acknowledge(seq).unwrap();
            }
            Output::Ready { seq } => {
                ready = true;
                session.acknowledge(seq).unwrap();
            }
            Output::Exit { code } => assert_eq!(code, 0),
            Output::Eof => break,
            _ => panic!("Unexpected replay event"),
        }
    }
    assert!(ready);
    assert_eq!(replayed, original);
    session.close().unwrap();
}

#[test]
fn journal_batches_short_writes_without_crossing_resizes_or_transport_limits() {
    let mut flow = Flow::default();
    for byte in "é\x1b[2J".as_bytes().iter().cycle().take(CHUNK + 1) {
        flow.record(Record::Data(vec![*byte]));
    }
    flow.record(Record::Size(100, 25));
    flow.record(Record::Data(vec![1]));
    flow.record(Record::Data(vec![2]));
    let [Record::Data(first), Record::Data(last), Record::Size(100, 25), Record::Data(after)] =
        flow.journal.as_slice()
    else {
        panic!("unexpected journal layout")
    };
    assert_eq!(first.len(), CHUNK);
    let expected: Vec<_> = "é\x1b[2J".bytes().cycle().take(CHUNK + 1).collect();
    assert_eq!([first.as_slice(), last.as_slice()].concat(), expected);
    assert_eq!(after, &[1, 2]);
    assert_eq!(
        flow.journal_bytes,
        flow.journal.iter().map(Record::cost).sum::<usize>()
    );
}

#[test]
fn replay_budget_discards_incomplete_history_instead_of_replaying_partial_vt() {
    let mut flow = Flow::default();
    for _ in 0..(REPLAY_LIMIT / CHUNK + 2) {
        flow.record(Record::Data(vec![b'x'; CHUNK]));
    }
    assert!(flow.incomplete);
    assert!(flow.journal.is_empty());
    assert_eq!(flow.journal_bytes, 0);
    flow.record(Record::Size(100, 30));
    assert!(flow.journal.is_empty());
}

#[test]
fn output_requires_ack_and_rejects_invalid_acknowledgements() {
    let (output, receive) = channel();
    let mut session = TerminalSession::spawn(2, launch(
            "import os; data=b'x'*1048576; offset=0\nwhile offset<len(data): offset+=os.write(1,data[offset:])"
        ), output).unwrap();
    let Output::Data { seq, bytes } = receive.recv_timeout(Duration::from_secs(5)).unwrap() else {
        panic!("Expected output")
    };
    assert!(!bytes.is_empty() && bytes.len() <= CHUNK);
    assert!(
        receive.recv_timeout(Duration::from_millis(100)).is_err(),
        "Output bypassed backpressure"
    );
    assert!(session.acknowledge(seq + 1).is_err());
    session.acknowledge(seq).unwrap();
    assert!(session.acknowledge(0).is_err());
    let remaining = drain(&session, &receive);
    assert_eq!(bytes.len() + remaining.len(), 1048576);
    assert!(remaining.iter().all(|byte| *byte == b'x'));
    session.close().unwrap();
}

#[test]
fn resize_input_and_close_include_other_job_control_groups() {
    let (output, receive) = channel();
    let mut session = TerminalSession::spawn(3, launch(
            "import os,subprocess,time,sys\nchild=subprocess.Popen(['/usr/bin/python3','-c','import time; time.sleep(60)'],preexec_fn=os.setpgrp)\nprint('CHILD='+str(child.pid),flush=True)\nline=sys.stdin.readline()\nprint('SIZE='+str(os.get_terminal_size(0).columns)+'x'+str(os.get_terminal_size(0).lines),flush=True)\ntime.sleep(60)"
        ), output).unwrap();
    let mut collected = Vec::new();
    let child = loop {
        let Output::Data { seq, bytes } = receive.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("Expected child PID")
        };
        collected.extend(bytes);
        session.acknowledge(seq).unwrap();
        let text = String::from_utf8_lossy(&collected);
        if let Some(line) = text.lines().find(|line| line.starts_with("CHILD=")) {
            if text.ends_with('\n') {
                break line[6..].trim().parse::<i32>().unwrap();
            }
        }
    };
    session.resize(123, 37).unwrap();
    session
        .queue_input(b"probe\n".to_vec())
        .unwrap()
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    while !String::from_utf8_lossy(&collected).contains("SIZE=123x37") {
        let Output::Data { seq, bytes } = receive.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("Expected size report")
        };
        collected.extend(bytes);
        session.acknowledge(seq).unwrap();
    }
    assert!(session.resize(0, 0).is_err());
    session.close().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let stat = std::fs::read_to_string(format!("/proc/{child}/stat"));
        if stat.as_ref().map_or(true, |s| {
            s.rsplit_once(')').unwrap().1.trim_start().starts_with('Z')
        }) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Job-control child survived close"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn assert_dead(pid: i32) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"));
        if stat.as_ref().map_or(true, |s| {
            s.rsplit_once(')').unwrap().1.trim_start().starts_with('Z')
        }) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "Detached descendant {pid} survived"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn detached_descendants_die_and_resources_release_without_status_polling() {
    let (output, receive) = channel();
    let mut session = TerminalSession::spawn(30, launch(
            "import os,time\nif os.fork()==0:\n os.setsid()\n if os.fork()==0:\n  print(os.getpid(),flush=True); time.sleep(60)\n os._exit(0)\ntime.sleep(.2); os._exit(9)"
        ), output).unwrap();
    let group = session.control.group_directory();
    let bytes = drain(&session, &receive);
    let pid = String::from_utf8(bytes).unwrap().trim().parse().unwrap();
    let (lock, notify) = &*session.resources;
    let resources = lock.lock().unwrap();
    let (resources, _) = notify
        .wait_timeout_while(resources, Duration::from_secs(5), |r| !r.completed)
        .unwrap();
    assert!(resources.completed);
    assert!(session.control.released() && resources.input.is_none());
    assert!(matches!(resources.status, Status::Exited { code: 9 }));
    drop(resources);
    assert_dead(pid);
    assert!(!group.exists());
    session.close().unwrap();
}

#[test]
fn close_interrupts_unacknowledged_output_and_blocked_input() {
    let (output, receive) = channel();
    let mut session = TerminalSession::spawn(
        31,
        launch("import os,tty; tty.setraw(0)\nwhile True: os.write(1,b'x'*8192)"),
        output,
    )
    .unwrap();
    assert!(matches!(
        receive.recv_timeout(Duration::from_secs(5)).unwrap(),
        Output::Data { .. }
    ));
    let mut pending = Vec::new();
    for _ in 0..100 {
        if let Ok(result) = session.queue_input(vec![b'x'; 8192]) {
            pending.push(result);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!pending.is_empty());
    let before = Instant::now();
    session.close().unwrap();
    assert!(before.elapsed() < Duration::from_secs(5));
    for result in pending {
        assert!(result.recv_timeout(Duration::from_secs(1)).is_ok());
    }
    assert!(session.resources.0.lock().unwrap().completed);
}

#[test]
fn input_queue_pressure_rejects_overflow_and_close_cancels_pending_writes() {
    let (output, receive) = channel();
    let mut session = TerminalSession::spawn(
        39,
        launch("import os,tty,time; tty.setraw(0); print('RAW_READY',flush=True); time.sleep(60)"),
        output,
    )
    .unwrap();
    let mut ready = Vec::new();
    while !String::from_utf8_lossy(&ready).contains("RAW_READY") {
        let Output::Data { seq, bytes } = receive.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("Expected raw-mode readiness output");
        };
        ready.extend(bytes);
        session.acknowledge(seq).unwrap();
    }
    assert_eq!(
        session.queue_input(vec![b'x'; 8193]).unwrap_err(),
        "Input chunk exceeds 8 KiB"
    );

    // The raw child never reads. Fill the real kernel PTY input buffer until
    // one accepted write stays blocked, rather than relying on thread timing.
    let mut blocked = None;
    for _ in 0..128 {
        let completion = session.queue_input(vec![b'x'; 8192]).unwrap();
        match completion.recv_timeout(Duration::from_millis(100)) {
            Ok(result) => result.unwrap(),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                blocked = Some(completion);
                break;
            }
            Err(error) => panic!("Writer disconnected before cancellation: {error}"),
        }
    }
    let blocked = blocked.expect("Raw PTY input never became backpressured");
    let queued = session
        .queue_input(b"queued after blocked write".to_vec())
        .unwrap();
    let before = Instant::now();
    assert!(session.queue_input(b"must be rejected".to_vec()).is_err());
    assert!(
        before.elapsed() < Duration::from_secs(1),
        "Full input queue blocked its caller"
    );
    assert!(matches!(session.status().unwrap(), Status::Running));
    assert!(matches!(blocked.try_recv(), Err(mpsc::TryRecvError::Empty)));
    assert!(matches!(queued.try_recv(), Err(mpsc::TryRecvError::Empty)));

    let before = Instant::now();
    session.close().unwrap();
    assert!(before.elapsed() < Duration::from_secs(5));
    for completion in [blocked, queued] {
        assert!(
            completion
                .recv_timeout(Duration::from_secs(1))
                .unwrap()
                .is_err(),
            "Cancelled pending write was reported as successful"
        );
    }
    assert!(session.resources.0.lock().unwrap().completed);
    assert!(session.queue_input(b"after close".to_vec()).is_err());
}

#[test]
fn crash_owner_fixture() {
    let Ok(path) = std::env::var("TERMINAL_TEST_CRASH_STATE") else {
        return;
    };
    let mut sessions = Vec::new();
    let mut state = Vec::new();
    for id in 32..35 {
        let (output, receive) = channel();
        let session = TerminalSession::spawn(id, launch(
            "import os,subprocess,time; child=subprocess.Popen(['/usr/bin/python3','-c','import time; time.sleep(60)'],start_new_session=True); print(child.pid,flush=True); time.sleep(60)"
        ), output).unwrap();
        let Output::Data { bytes, .. } = receive.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("Missing PID")
        };
        state.push((
            session.control.group_directory(),
            String::from_utf8(bytes)
                .unwrap()
                .trim()
                .parse::<i32>()
                .unwrap(),
        ));
        sessions.push(session);
    }
    std::fs::write(
        &path,
        serde_json::to_vec(&(state, crate::system::watchdog_pid())).unwrap(),
    )
    .unwrap();
    loop {
        if std::path::Path::new(&path).with_extension("probe").exists() {
            let (output, _) = channel();
            let rejected =
                TerminalSession::spawn(35, launch("import time; time.sleep(60)"), output).is_err();
            std::fs::write(
                std::path::Path::new(&path).with_extension("rejected"),
                rejected.to_string(),
            )
            .unwrap();
            std::thread::park();
        }
        std::thread::park_timeout(Duration::from_millis(20));
    }
}

#[test]
fn application_death_watchdog_kills_detached_children() {
    check_shared_watchdog_cleanup(true);
}

#[test]
fn watchdog_death_stops_all_terminals_and_refuses_unprotected_launches() {
    check_shared_watchdog_cleanup(false);
}

fn check_shared_watchdog_cleanup(kill_owner: bool) {
    struct Owner(std::process::Child);
    impl Drop for Owner {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let path = std::env::temp_dir().join(format!(
        "terminal-crash-test-{}-{kill_owner}",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("probe"));
    let _ = std::fs::remove_file(path.with_extension("rejected"));
    let mut owner = Owner(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "terminal_session::tests::crash_owner_fixture",
                "--nocapture",
            ])
            .env("TERMINAL_TEST_CRASH_STATE", &path)
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let (terminals, watchdog): (Vec<(std::path::PathBuf, i32)>, u32) = loop {
        if let Ok(bytes) = std::fs::read(&path) {
            if let Ok(value) = serde_json::from_slice(&bytes) {
                break value;
            }
        }
        assert!(Instant::now() < deadline, "Fixture never launched");
        std::thread::sleep(Duration::from_millis(20));
    };
    if kill_owner {
        owner.0.kill().unwrap();
        owner.0.wait().unwrap();
    } else {
        assert_eq!(unsafe { libc::kill(watchdog as i32, libc::SIGKILL) }, 0);
        assert!(owner.0.try_wait().unwrap().is_none());
    }
    for (_, pid) in &terminals {
        assert_dead(*pid);
    }
    assert_dead(watchdog as i32);
    let deadline = Instant::now() + Duration::from_secs(5);
    while terminals.iter().any(|(group, _)| group.exists()) {
        assert!(
            Instant::now() < deadline,
            "Watchdog did not remove empty cgroup"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    if !kill_owner {
        std::fs::write(path.with_extension("probe"), "probe").unwrap();
        while !path.with_extension("rejected").exists() {
            assert!(
                Instant::now() < deadline,
                "Owner did not check watchdog failure"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            std::fs::read_to_string(path.with_extension("rejected")).unwrap(),
            "true"
        );
    }
    let _ = std::fs::remove_file(path);
}

#[test]
fn concurrent_terminals_share_one_watchdog_and_close_independently() {
    let barrier = Arc::new(std::sync::Barrier::new(4));
    let mut terminals = std::thread::scope(|scope| {
        let threads: Vec<_> = (100..104)
            .map(|id| {
                let barrier = barrier.clone();
                scope.spawn(move || {
                    barrier.wait();
                    let (output, receive) = channel();
                    let session = TerminalSession::spawn(
                        id,
                        launch("import os,time; print(os.getpid(),flush=True); time.sleep(60)"),
                        output,
                    )
                    .unwrap();
                    let Output::Data { seq, bytes } =
                        receive.recv_timeout(Duration::from_secs(5)).unwrap()
                    else {
                        panic!("Missing PID")
                    };
                    session.acknowledge(seq).unwrap();
                    let pid: i32 = String::from_utf8(bytes).unwrap().trim().parse().unwrap();
                    (session, pid)
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Vec<_>>()
    });
    let watchdog = crate::system::watchdog_pid();
    let mut watchdogs = std::collections::HashSet::new();
    for task in std::fs::read_dir("/proc/self/task").unwrap().flatten() {
        let Ok(children) = std::fs::read_to_string(task.path().join("children")) else {
            continue;
        };
        for pid in children.split_whitespace() {
            let Ok(args) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
                continue;
            };
            if args
                .split(|byte| *byte == 0)
                .any(|arg| arg == b"--internal-terminal-watchdog")
            {
                watchdogs.insert(pid.parse::<u32>().unwrap());
            }
        }
    }
    assert_eq!(watchdogs, std::collections::HashSet::from([watchdog]));
    let watchdog_group = std::fs::read_to_string(format!("/proc/{watchdog}/cgroup")).unwrap();
    for (session, pid) in &terminals {
        let group = session.control.group_directory();
        let group_name = group.file_name().unwrap().to_str().unwrap();
        assert!(std::fs::read_to_string(format!("/proc/{pid}/cgroup"))
            .unwrap()
            .contains(group_name));
        assert!(!watchdog_group.contains(group_name));
        assert!(
            std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"))
                .unwrap()
                .trim()
                .is_empty(),
            "A per-terminal watchdog was forked"
        );
    }
    let (mut first, pid) = terminals.remove(0);
    first.close().unwrap();
    assert_dead(pid);
    for (session, _) in &mut terminals {
        assert!(matches!(session.status().unwrap(), Status::Running));
        session.close().unwrap();
    }
    assert_eq!(unsafe { libc::kill(watchdog as i32, 0) }, 0);
}

#[test]
fn missing_directory_and_executable_fail_without_creating_directories() {
    let (output, _) = channel();
    let mut request = launch("pass");
    request.cwd = format!("/tmp/terminal-prototype-missing-{}", std::process::id());
    let directory = request.cwd.clone();
    assert!(TerminalSession::spawn(4, request, output).is_err());
    assert!(!std::path::Path::new(&directory).exists());
    let (output, _) = channel();
    let mut request = launch("pass");
    request.executable = Some("/nonexistent/terminal-prototype-executable".into());
    assert!(TerminalSession::spawn(5, request, output).is_err());
}

#[test]
fn terminal_path_includes_application_directory_and_explicit_override_wins() {
    let parent = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let (output, receive) = channel();
    let mut session = TerminalSession::spawn(
        901,
        launch("import os; print(os.environ['PATH'], end='')"),
        output,
    )
    .unwrap();
    let path = String::from_utf8(drain(&session, &receive)).unwrap();
    assert_eq!(std::env::split_paths(&path).next().unwrap(), parent);
    session.close().unwrap();

    let (output, receive) = channel();
    let mut command = launch("import os; print(os.environ['PATH'], end='')");
    command.env.insert("PATH".into(), "/usr/bin:/bin".into());
    let mut session = TerminalSession::spawn(902, command, output).unwrap();
    assert_eq!(drain(&session, &receive), b"/usr/bin:/bin");
    session.close().unwrap();
}

#[test]
fn exit_notification_bypasses_pending_output_and_survives_reattachment() {
    let (output, receive) = channel();
    let mut session = TerminalSession::spawn(
        88,
        launch("import os; os.write(1, b'final output'); os.read(0, 1); os._exit(23)"),
        output,
    )
    .unwrap();
    // Deliberately do not ACK: process exit must not depend on painting or EOF.
    assert!(matches!(
        receive.recv_timeout(Duration::from_secs(5)).unwrap(),
        Output::Data { .. }
    ));
    session
        .queue_input(b"\n".to_vec())
        .unwrap()
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    assert!(matches!(
        receive.recv_timeout(Duration::from_secs(5)).unwrap(),
        Output::Exit { code: 23 }
    ));
    let (output, receive) = channel();
    session.attach(output).unwrap();
    assert!(matches!(
        receive.recv_timeout(Duration::from_secs(5)).unwrap(),
        Output::Exit { code: 23 }
    ));
    assert!(drain(&session, &receive).starts_with(b"final output"));
    session.close().unwrap();
}

#[test]
fn close_wakes_idle_reader_without_output_or_input() {
    let (output, receive) = channel();
    let mut session = TerminalSession::spawn(
        90,
        launch("import os,time; os.write(1,b'READY'); time.sleep(60)"),
        output,
    )
    .unwrap();
    let Output::Data { seq, bytes } = receive.recv_timeout(Duration::from_secs(5)).unwrap() else {
        panic!("Expected readiness output");
    };
    assert_eq!(bytes, b"READY");
    session.acknowledge(seq).unwrap();
    // Allow the reader to enter its indefinite readiness wait on a quiet PTY.
    assert!(receive.recv_timeout(Duration::from_millis(100)).is_err());
    session.close().unwrap();
    assert!(session.resources.0.lock().unwrap().completed);
}

#[test]
fn text_submission_separates_enter_from_paste() {
    for split in [false, true] {
        let (output, receive) = channel();
        let mut session = TerminalSession::spawn(
            1,
            launch(
                "import os,tty,select; tty.setraw(0); os.write(1,b'READY'); data=os.read(0,8192); assert data == 'review\\n日本語'.encode(), repr(data); assert not select.select([0],[],[],0.1)[0], 'Enter arrived inside paste window'; assert os.read(0,1) == b'\\r'; assert os.read(0,1) == b'Z'; os.write(1,b'SUBMITTED')",
            ),
            output,
        )
        .unwrap();
        let mut ready = Vec::new();
        while !ready.ends_with(b"READY") {
            match receive.recv_timeout(Duration::from_secs(5)).unwrap() {
                Output::Data { seq, bytes } => {
                    ready.extend(bytes);
                    session.acknowledge(seq).unwrap();
                }
                Output::Size { seq, .. } | Output::Ready { seq } => {
                    session.acknowledge(seq).unwrap();
                }
                _ => panic!("Probe exited before becoming ready"),
            }
        }
        assert!(session.queue_text(vec![b'x'; 8192], true).is_err());
        let text = "review\n日本語".as_bytes().to_vec();
        let submitted = if split {
            session
                .queue_text(text, false)
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
            session.queue_text(Vec::new(), true).unwrap()
        } else {
            session.queue_text(text, true).unwrap()
        };
        submitted
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        session
            .queue_input(b"Z".to_vec())
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert_eq!(drain(&session, &receive), b"SUBMITTED");
        session.close().unwrap();
    }
}

#[test]
fn program_status_receives_live_pty_reports_and_does_not_replay_queries() {
    let (output, receive) = channel();
    let mut session = TerminalSession::spawn(
        920,
        launch(
            r#"
import os, select, tty, time
tty.setraw(0)
os.write(1, b'\x1b]7501;?\x1b\\')
assert select.select([0], [], [], 5)[0], 'missing capability reply'
assert os.read(0, 100) == b'\x1b]7501;?\x1b\\'
for byte in b'\x1b]7501;state=blocked:kind=question:app=fixture\x07':
    os.write(1, bytes([byte]))
os.write(1, b'\x1b]7501;state=done:app=fixture\x1b\\')
assert not select.select([0], [], [], .3)[0], 'unexpected repeated reply'
os.write(1, b'finished')
"#,
        ),
        output,
    )
    .unwrap();
    let bytes = drain(&session, &receive);
    assert!(bytes.ends_with(b"finished"));
    let records = session.program_status.lock().unwrap().records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].state, program_status::State::Done);
    assert_eq!(records[0].app.as_deref(), Some("fixture"));
    assert_eq!(session.program_status.lock().unwrap().unread, 2);
    let (output, replay) = channel();
    session.attach(output).unwrap();
    let replayed = drain(&session, &replay);
    assert_eq!(replayed, bytes);
    assert_eq!(
        session.program_status.lock().unwrap().unread,
        2,
        "replay cannot recreate notifications"
    );
    session.close().unwrap();
}

#[test]
fn watch_orders_live_status_after_tokens_and_wakes_on_exit_and_close() {
    use std::sync::mpsc::RecvTimeoutError;
    let (output, receive) = channel();
    let session = TerminalSession::spawn(
        921,
        launch(
            r#"
import os, sys
os.write(1, b'\x1b]7501;state=idle\x07')
sys.stdin.readline()
os.write(1, b'\x1b]7501;state=working\x07working\n')
os.write(1, b'\x1b]7501;state=idle\x1b\\ready\n')
sys.stdin.readline()
sys.exit(5)
"#,
        ),
        output,
    )
    .unwrap();
    let watch = session.watch.clone();
    assert_eq!(watch.runtime(), 921);
    // Unacknowledged output is not yet parsed by Ghostty, so it does not count.
    let first = loop {
        match receive
            .recv_timeout(Duration::from_secs(5))
            .expect("PTY stalled")
        {
            Output::Data { seq, .. } => break seq,
            Output::Size { seq, .. } | Output::Ready { seq } => session.acknowledge(seq).unwrap(),
            _ => {}
        }
    };
    let (idle, reached) = watch.wait_until(Instant::now() + Duration::from_secs(5), |o| {
        o.state == Some(program_status::State::Idle)
    });
    assert!(reached);
    assert_eq!(idle.output, watch.observe().output);
    session.acknowledge(first).unwrap();
    assert!(watch.observe().output > idle.output);

    let token = watch.token();
    let consumer = {
        let session_flow = &session;
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| {
                watch.wait_until(Instant::now() + Duration::from_secs(10), |o| {
                    o.since > token.status && o.state == Some(program_status::State::Idle)
                })
            });
            session_flow.queue_text(b"go\n".to_vec(), false).unwrap();
            loop {
                match receive.recv_timeout(Duration::from_millis(100)) {
                    Ok(
                        Output::Data { seq, .. } | Output::Size { seq, .. } | Output::Ready { seq },
                    ) => session_flow.acknowledge(seq).unwrap(),
                    Ok(_) | Err(RecvTimeoutError::Timeout) if waiter.is_finished() => break,
                    Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => panic!("PTY channel closed"),
                }
            }
            waiter.join().unwrap()
        })
    };
    let (observed, reached) = consumer;
    assert!(reached, "idle after working must follow the token");
    assert!(observed.since > token.status);

    session.queue_text(b"exit\n".to_vec(), false).unwrap();
    let (exited, reached) = watch.wait_until(Instant::now() + Duration::from_secs(10), |o| {
        o.exited.is_some()
    });
    assert!(reached);
    assert_eq!(exited.exited, Some(5));
    assert!(!exited.closed);
    let mut session = session;
    session.close().unwrap();
    assert!(
        watch.observe().closed,
        "closing releases waiters bound to the runtime"
    );
}

#[test]
fn remote_output_window_bounds_reordered_acks_and_replays_after_disconnect() {
    let (output, receive) = channel();
    let mut session = TerminalSession::spawn(
        71,
        launch("import os,time; os.write(1,b'x'*262144); time.sleep(0.1)"),
        output.windowed(),
    )
    .unwrap();
    let mut pending = Vec::new();
    for _ in 0..8 {
        let Output::Data { seq, .. } = receive.recv_timeout(Duration::from_secs(5)).unwrap() else {
            panic!("Expected PTY output")
        };
        pending.push(seq);
    }
    assert!(session.acknowledge(pending[7] + 1).is_err());
    for seq in pending[1..].iter().rev() {
        session.acknowledge(*seq).unwrap();
    }
    assert!(session.acknowledge(pending[7]).is_err());
    assert!(receive.recv_timeout(Duration::from_millis(43)).is_err());
    session.acknowledge(pending[0]).unwrap();
    let Output::Data { seq, .. } = receive.recv_timeout(Duration::from_secs(5)).unwrap() else {
        panic!("Window did not reopen")
    };
    session.disconnect();
    let (output, replay) = channel();
    session.attach(output.windowed()).unwrap();
    assert!(session.acknowledge(seq).is_err());
    assert_eq!(drain(&session, &replay), vec![b'x'; 262144]);
    session.close().unwrap();
}

#[test]
fn pipelined_input_orders_real_pty_writes_and_discards_stale_batches() {
    let (output, receive) = channel();
    let mut session = TerminalSession::spawn(
        45,
        launch("import tty,os; tty.setraw(0); print('ready'); data=b''\nwhile len(data)<8: data+=os.read(0,8-len(data))\nos.write(1,data)"),
        output,
    ).unwrap();
    let Output::Data { seq, .. } = receive.recv_timeout(Duration::from_secs(5)).unwrap() else {
        panic!("PTY readiness missing")
    };
    session.acknowledge(seq).unwrap();
    assert!(session.batch(1, 1, vec![0; 8193]).is_err());
    let stale = session.batch(1, 1, b"stale".to_vec()).unwrap();
    session.disconnect();
    let (output, receive) = channel();
    let generation = session.attach(output).unwrap().input_generation;
    assert!(stale.write().is_err());
    std::thread::scope(|scope| {
        for seq in (1..=8).rev() {
            let request = session
                .batch(generation, seq, vec![b'0' + seq as u8])
                .unwrap();
            scope.spawn(move || assert_eq!(request.write().unwrap(), seq));
        }
    });
    let bytes = drain(&session, &receive);
    assert!(bytes.ends_with(b"12345678"));
    session.close().unwrap();
}

#[test]
fn password_mode_precedes_the_prompt_and_clears_after_echo_returns() {
    let (output, receive) = channel();
    let mut session = TerminalSession::spawn(
        46,
        launch(
            r#"import termios
s = termios.tcgetattr(0)
s[3] = (s[3] | termios.ICANON) & ~termios.ECHO
termios.tcsetattr(0, termios.TCSANOW, s)
input('Private: ')
s[3] |= termios.ECHO
termios.tcsetattr(0, termios.TCSANOW, s)
input('Normal: ')"#,
        ),
        output,
    )
    .unwrap();
    let next = || receive.recv_timeout(Duration::from_secs(5)).unwrap();
    for expected in [true, false] {
        assert!(matches!(next(), Output::InputPrivacy {private} if private==expected));
        let Output::Data { seq, .. } = next() else {
            panic!("Missing prompt")
        };
        session.acknowledge(seq).unwrap();
        session
            .queue_input(vec![b'\n'])
            .unwrap()
            .recv()
            .unwrap()
            .unwrap();
    }
    session.close().unwrap();
}
