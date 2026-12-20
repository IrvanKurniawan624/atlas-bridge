use atlas_bridge_core::{Event, Message, Protocol};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::process::{Command, Stdio};

const PROTOCOL: Protocol = Protocol {
    controller: "control",
    agents: &["alpha", "beta"],
};

fn now() -> DateTime<Utc> {
    "2026-01-01T00:00:00Z".parse().unwrap()
}

fn message() -> Message<'static> {
    Message {
        agent: None,
        kind: None,
        runtime: "cli",
        summary: "test",
        body: "hello",
    }
}

#[test]
fn enforce_peer_and_stop_on_failure() {
    let first = PROTOCOL.make(None, message(), now()).unwrap();
    assert!(
        PROTOCOL
            .make(
                Some(&first),
                Message {
                    agent: Some("beta"),
                    ..message()
                },
                now()
            )
            .is_err()
    );
    let failure = PROTOCOL
        .make(
            Some(&first),
            Message {
                kind: Some("failed"),
                ..message()
            },
            now(),
        )
        .unwrap();
    assert!(PROTOCOL.make(Some(&failure), message(), now()).is_err());
}

#[derive(Deserialize)]
struct Case {
    history: Vec<Event>,
    event: serde_json::Value,
    sender: String,
    expected: Option<bool>,
}

#[test]
fn compare_with_python() {
    let mut history = Vec::new();
    for sender in ["control", "alpha"].into_iter().cycle().take(6) {
        let event = PROTOCOL.make(history.last(), message(), now()).unwrap();
        assert!(
            PROTOCOL
                .receive(&mut history, event, sender, now())
                .unwrap()
        );
    }
    assert!(PROTOCOL.make(history.last(), message(), now()).is_err());

    let mut child = Command::new(std::env::var_os("PYTHON").unwrap_or_else(|| "python".into()))
        .args(["-I", "-B", "tests/reference.py"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    serde_json::to_writer(child.stdin.take().unwrap(), &history).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let cases: Vec<Case> = serde_json::from_slice(&output.stdout).unwrap();
    println!("Checking {} Python decisions", cases.len());
    assert!(cases.len() >= 60);
    for (index, mut case) in cases.into_iter().enumerate() {
        let before = case.history.clone();
        let actual = Event::decode(&serde_json::to_vec(&case.event).unwrap())
            .ok()
            .and_then(|event| {
                PROTOCOL
                    .receive(&mut case.history, event, &case.sender, now())
                    .ok()
            });
        assert_eq!(actual, case.expected, "case {index}");
        if actual != Some(true) {
            assert!(case.history == before);
        }
    }
}

#[test]
fn reject_positional_and_duplicate_fields() {
    let event = PROTOCOL.make(None, message(), now()).unwrap();
    let raw = serde_json::to_string(&event).unwrap();
    let duplicate = format!(r#"{{"version":1,{}"#, &raw[1..]);
    assert!(Event::decode(duplicate.as_bytes()).is_err());
    assert!(Event::decode(b"[]").is_err());
    assert!(Event::decode(raw.as_bytes()).unwrap() == event);
}
