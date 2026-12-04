//! Deterministic cleanup ownership tests hold worker completion explicitly.
use super::*;
use std::{
    sync::{atomic::Ordering, mpsc},
    thread,
};

struct HeldJob(Arc<crate::plugins::Job>);
impl HeldJob {
    fn new() -> Self {
        Self(Arc::new(crate::plugins::Job::default()))
    }
    fn wait_for_cancel(&self) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !self.0.cancel.load(Ordering::Acquire) {
            assert!(
                Instant::now() < deadline,
                "Cleanup never requested cancellation"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }
    fn finish(&self) {
        self.0.finished.store(true, Ordering::Release);
    }
}
impl Drop for HeldJob {
    fn drop(&mut self) {
        self.finish();
    }
}

fn fixture() -> (Shared, u64, u64) {
    let mut registry = SessionRegistry::default();
    let directory = std::env::temp_dir().to_string_lossy().into_owned();
    registry
        .create("Closing".into(), directory.clone())
        .unwrap();
    let first = registry.workspace.sessions[0].tabs[0].id;
    registry.create("Unrelated".into(), directory).unwrap();
    let other = registry.workspace.sessions[1].tabs[0].id;
    (Arc::new(Mutex::new(registry)), first, other)
}

#[test]
fn slow_close_releases_registry_and_reserves_only_its_targets() {
    let (shared, tab, other) = fixture();
    let job = HeldJob::new();
    shared
        .lock()
        .unwrap()
        .runtime
        .plugin_jobs
        .insert(tab, job.0.clone());
    let worker_shared = shared.clone();
    let worker = thread::spawn(move || close_tab(&worker_shared, tab, true, true));
    job.wait_for_cancel();
    let reader_shared = shared.clone();
    let (send, receive) = mpsc::channel();
    let reader = thread::spawn(move || {
        let mut registry = reader_shared.lock().unwrap();
        registry
            .rename_tab(other, "Still responsive".into())
            .unwrap();
        registry
            .set_tab_notification(other, "progress".into(), 1)
            .unwrap();
        assert_eq!(
            registry.snapshot().sessions[1].tabs[0].name,
            "Still responsive"
        );
        assert!(registry
            .rename_tab(tab, "Stale edit".into())
            .err()
            .unwrap()
            .starts_with("busy:"));
        send.send(()).unwrap();
    });
    let responsive = receive.recv_timeout(Duration::from_secs(1));
    // Release even on a failed assertion, so broken locking cannot strand a worker.
    if responsive.is_err() {
        job.finish();
    }
    assert!(
        responsive.is_ok(),
        "Unrelated registry work blocked behind cleanup"
    );
    reader.join().unwrap();
    assert!(attach(&shared, tab, "replacement".into())
        .unwrap_err()
        .starts_with("busy:"));
    assert!(shutdown(&shared, true).unwrap_err().starts_with("busy:"));
    assert!(!job.0.finished.load(Ordering::Acquire));
    job.finish();
    worker.join().unwrap().unwrap();
    let registry = shared.lock().unwrap();
    assert!(registry.workspace.sessions[0].tabs.is_empty());
    assert_eq!(registry.workspace.archives.len(), 1);
    assert!(!registry.runtime.has_cleanup());
}

#[test]
fn reattachment_waits_for_both_job_types_and_stale_detach_preserves_replacement() {
    let (shared, tab, _) = fixture();
    attach(&shared, tab, "old".into()).unwrap();
    let process = HeldJob::new();
    let http = HeldJob::new();
    {
        let mut registry = shared.lock().unwrap();
        registry.runtime.plugin_jobs.insert(tab, process.0.clone());
        registry
            .runtime
            .http_jobs
            .insert((tab, "request".into()), http.0.clone());
    }
    let worker_shared = shared.clone();
    let worker = thread::spawn(move || attach(&worker_shared, tab, "new".into()));
    process.wait_for_cancel();
    http.wait_for_cancel();
    assert!(detach(&shared, tab, "old")
        .unwrap_err()
        .starts_with("busy:"));
    process.finish();
    assert!(shared.lock().unwrap().runtime.tab_reserved(tab));
    http.finish();
    worker.join().unwrap().unwrap();
    let replacement = HeldJob::new();
    shared
        .lock()
        .unwrap()
        .runtime
        .plugin_jobs
        .insert(tab, replacement.0.clone());
    detach(&shared, tab, "old").unwrap();
    let registry = shared.lock().unwrap();
    assert_eq!(registry.runtime.sdk_attachments[&tab], "new");
    assert!(Arc::ptr_eq(
        &registry.runtime.plugin_jobs[&tab],
        &replacement.0
    ));
    assert!(!replacement.0.cancel.load(Ordering::Acquire));
}

#[test]
fn timeout_releases_reservation_and_retains_unfinished_jobs_for_retry() {
    let (shared, tab, other) = fixture();
    attach(&shared, tab, "old".into()).unwrap();
    let job = HeldJob::new();
    shared
        .lock()
        .unwrap()
        .runtime
        .plugin_jobs
        .insert(tab, job.0.clone());
    assert!(detach(&shared, tab, "old")
        .unwrap_err()
        .contains("cleanup timed out"));
    {
        let mut registry = shared.lock().unwrap();
        assert!(!registry.runtime.has_cleanup());
        assert!(Arc::ptr_eq(&registry.runtime.plugin_jobs[&tab], &job.0));
        assert_eq!(registry.runtime.sdk_attachments[&tab], "old");
        registry.rename_tab(other, "Unaffected".into()).unwrap();
    }
    job.finish();
    detach(&shared, tab, "old").unwrap();
    assert!(!shared
        .lock()
        .unwrap()
        .runtime
        .sdk_attachments
        .contains_key(&tab));
}

#[test]
fn shutdown_waits_for_cleanup_and_blocks_new_runtime_owners() {
    let (shared, tab, other) = fixture();
    let job = HeldJob::new();
    shared
        .lock()
        .unwrap()
        .runtime
        .http_jobs
        .insert((tab, "request".into()), job.0.clone());
    let worker_shared = shared.clone();
    let (send, receive) = mpsc::channel();
    let worker = thread::spawn(move || send.send(shutdown(&worker_shared, true)).unwrap());
    job.wait_for_cancel();
    assert!(
        receive.try_recv().is_err(),
        "Shutdown completed before worker cleanup"
    );
    assert!(attach(&shared, other, "late".into())
        .unwrap_err()
        .starts_with("busy:"));
    {
        let mut registry = shared.lock().unwrap();
        assert_eq!(registry.snapshot().sessions.len(), 2);
        assert!(registry
            .create(
                "Late session".into(),
                std::env::temp_dir().to_string_lossy().into()
            )
            .err()
            .unwrap()
            .starts_with("busy:"));
    }
    job.finish();
    receive
        .recv_timeout(Duration::from_secs(1))
        .unwrap()
        .unwrap();
    worker.join().unwrap();
    let registry = shared.lock().unwrap();
    assert!(registry.runtime.http_jobs.is_empty());
    assert!(!registry.runtime.shutdown_reserved());
    assert!(registry.runtime.shutdown_complete);
    drop(registry);
    assert!(attach(&shared, other, "after-shutdown".into())
        .unwrap_err()
        .starts_with("busy:"));
}
