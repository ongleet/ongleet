use super::*;

fn report(status: &mut Status, payload: &str) -> bool {
    status
        .feed(format!("\x1b]7501;{payload}\x1b\\").as_bytes())
        .0
}

#[test]
fn fragmented_status_queries_records_and_inheritance() {
    let wire = b"\x1b]7501;?\x07\x1b]7501;state=working:app=build\x1b\\\x1b]7501;state=blocked:id=test:kind=permission:progress=35:msg=QXBwcm92ZT8\x07";
    for split in 0..=wire.len() {
        let mut status = Status::default();
        let (_, first) = status.feed(&wire[..split]);
        let (_, second) = status.feed(&wire[split..]);
        assert_eq!(first.or(second).unwrap(), b"\x1b]7501;?\x07");
        let records = status.records();
        assert_eq!(records.len(), 2);
        assert_eq!(records[1].app.as_deref(), Some("build"));
        assert_eq!(records[1].message.as_deref(), Some("Approve?"));
        assert_eq!(records[1].progress, Some(35));
        assert_eq!(records[1].kind.as_deref(), Some("permission"));
        assert_eq!(status.unread, 1);
    }
}

#[test]
fn invalid_fields_do_not_corrupt_existing_status() {
    let mut status = Status::default();
    report(&mut status, "state=working:app=test");
    let original = status.records();
    for payload in [
        "state=future",
        "state=done:id=",
        "state=done:id=bad!",
        "state=done:id=bad//path",
        "state=done:id=/",
        "state=done:msg=Cg==",
        "state=done:title=wog=",
        "state=done:msg=YQ=",
        "state=done:msg=/w==",
        "state=done:msg=YR==",
    ] {
        assert!(!report(&mut status, payload), "{payload}");
        assert_eq!(status.records(), original, "{payload}");
    }
    assert!(report(
        &mut status,
        "state=working:state=blocked:kind=future:app=bad/name:progress=999:future=ok:broken"
    ));
    let records = status.records();
    assert_eq!(records[0].state, State::Blocked);
    assert_eq!(records[0].kind, None);
    assert_eq!(records[0].progress, None);
    assert_eq!(records[0].app, None);
    assert!(!report(
        &mut status,
        &format!("state=done:msg={}", "A".repeat(2733))
    ));
}

#[test]
fn clear_replacement_lifetimes_and_notification_acknowledgement() {
    let mut status = Status::default();
    report(&mut status, "state=working:app=build:progress=50");
    report(&mut status, "state=done:id=tests");
    assert_eq!(status.unread, 1);
    assert!(!report(&mut status, "state=done:id=tests"));
    assert_eq!(status.unread, 1);
    report(
        &mut status,
        "state=blocked:id=approval:kind=permission:progress=10",
    );
    let unread = status.unread;
    report(
        &mut status,
        "state=blocked:id=approval:kind=permission:progress=20",
    );
    assert_eq!(
        status.unread, unread,
        "progress changes cannot spam unread counts"
    );
    report(&mut status, "state=clear:id=approval");
    status.focus(true);
    assert_eq!(status.unread, 0);
    report(&mut status, "state=error:id=lint");
    assert_eq!(status.unread, 0);
    status.focus(false);
    report(&mut status, "state=blocked:id=tests/child:kind=question");
    report(&mut status, "state=idle:id=tests-sibling");
    report(&mut status, "state=clear:id=tests");
    assert_eq!(status.records().len(), 3);
    assert!(status.records().iter().any(|r| r.id == "tests-sibling"));
    status.feed(b"\x1b]133;A\x07");
    let records = status.records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].state, State::Error);
    status.feed(b"\x1bc");
    assert!(status.records().is_empty());
}

#[test]
fn parser_ignores_strings_cancellations_and_oversized_reports() {
    let mut status = Status::default();
    let noise = format!("\x1bP\x1b]7501;state=done\x07\x1b\\\x1b_\x1b]7501;?\x07\x1b\\\x1b]7501;state=done\x18\x1b]7501;state=done:unknown={}\x07", "A".repeat(5000));
    for byte in noise.bytes() {
        let (changed, reply) = status.feed(&[byte]);
        assert!(!changed);
        assert!(reply.is_none());
    }
    assert!(status.records().is_empty());
    assert!(status.feed(b"\x1b]7501;?\x1b\\").1.is_some());
    assert!(report(&mut status, "state=working"));
}

#[test]
fn records_are_bounded_and_updates_preserve_the_most_recent() {
    let mut status = Status::default();
    for id in 0..64 {
        report(&mut status, &format!("state=working:id=t{id}"));
    }
    report(&mut status, "state=done:id=t0");
    report(&mut status, "state=working:id=extra");
    let records = status.records();
    assert_eq!(records.len(), 64);
    assert!(records.iter().any(|r| r.id == "t0"));
    assert!(!records.iter().any(|r| r.id == "t1"));
}

#[test]
fn wrappers_translate_to_common_records_without_changing_input_states() {
    let question = Record::from_activity(
        crate::codex::Activity::Question,
        crate::codex::Provider::Claude,
    )
    .unwrap();
    assert_eq!(question.state, State::Blocked);
    assert_eq!(question.kind.as_deref(), Some("question"));
    assert_eq!(question.source, "hooks");
    assert_eq!(question.app.as_deref(), Some("claude-code"));
    assert!(Record::from_activity(
        crate::codex::Activity::Stopped,
        crate::codex::Provider::Codex
    )
    .is_none());
}
