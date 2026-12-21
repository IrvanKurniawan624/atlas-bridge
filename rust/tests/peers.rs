use atlas_bridge_core::{
    mcp_check::{McpProbe, ServerSpec},
    peers::{MAX_TURNS, PeerStore},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};
use uuid::Uuid;

fn peers() -> Vec<String> {
    vec![
        "codex".into(),
        "claude".into(),
        "agy".into(),
        "extra".into(),
    ]
}

#[test]
fn peer_store_isolation_turns_idempotency_and_leases() {
    let dir = tempfile::Builder::new()
        .prefix("atlas-peers-")
        .tempdir()
        .unwrap();
    let list = peers();
    let agy = PeerStore::open(&dir.path().join("private"), "agy", &list).unwrap();
    let codex = PeerStore::open(&dir.path().join("private"), "codex", &list).unwrap();
    let claude = PeerStore::open(&dir.path().join("private"), "claude", &list).unwrap();
    let now = 1_767_225_600i64;

    // Self-send and unknown peer rejected.
    let rid1 = Uuid::new_v4().to_string();
    assert!(agy.send("agy", "self", "nope", &rid1, None, now).is_err());
    assert!(agy.send("other", "x", "y", &rid1, None, now).is_err());

    // Send & idempotent retry vs conflict.
    let r1 = agy
        .send("codex", "Review patch", "Check outbox.rs", &rid1, None, now)
        .unwrap();
    assert!(!r1.duplicate);
    assert_eq!(r1.turn, 1);
    assert_eq!(r1.status, "queued");

    let r1_dup = agy
        .send("codex", "Review patch", "Check outbox.rs", &rid1, None, now)
        .unwrap();
    assert!(r1_dup.duplicate);
    assert_eq!(r1_dup.conversation_id, r1.conversation_id);
    assert!(
        agy.send("codex", "Review patch", "Different body", &rid1, None, now)
            .is_err()
    );

    // Claude cannot see, peek, read, or cancel AGY -> Codex traffic.
    assert!(!claude.peek(now).unwrap());
    assert!(claude.list_inbox(None, now).unwrap().is_empty());
    assert!(claude.read("codex", &r1.conversation_id, now).is_err());
    assert!(
        claude
            .cancel("codex", &r1.conversation_id, &r1.task_id, now)
            .is_err()
    );

    // Codex claims and renews; wrong lease rejected; expired lease can be reclaimed.
    assert!(codex.peek(now).unwrap());
    let claim1 = codex.claim(now).unwrap().unwrap();
    assert!(
        codex
            .renew(&r1.conversation_id, "wrong-lease", now + 10)
            .is_err()
    );
    assert!(
        codex
            .reply(&r1.conversation_id, "wrong-lease", "bad", false, now + 10)
            .is_err()
    );
    // AGY cannot cancel while claimed.
    assert!(
        agy.cancel("codex", &r1.conversation_id, &r1.task_id, now + 10)
            .is_err()
    );
    // Reclaim after lease expiry.
    let claim2 = codex.claim(now + 121).unwrap().unwrap();
    assert_ne!(claim1.lease, claim2.lease);
    let renewed_until = codex
        .renew(&r1.conversation_id, &claim2.lease, now + 130)
        .unwrap();
    assert_eq!(renewed_until, now + 250);

    // Codex replies on turn 2; AGY cannot send follow-up before reply.
    let r2 = codex
        .reply(
            &r1.conversation_id,
            &claim2.lease,
            "Looks good",
            false,
            now + 140,
        )
        .unwrap();
    assert_eq!(r2.turn, 2);
    assert_eq!(r2.status, "replied");

    // Push through remaining turns up to MAX_TURNS (6).
    let mut turn = 2u8;
    while turn < MAX_TURNS {
        let req_id = Uuid::new_v4().to_string();
        let follow = agy
            .send(
                "codex",
                "Follow-up",
                "ping",
                &req_id,
                Some(&r1.conversation_id),
                now + 150,
            )
            .unwrap();
        assert_eq!(follow.turn, turn + 1);
        // A retry must keep the original operation and conversation binding.
        assert!(
            agy.send("codex", "Follow-up", "ping", &req_id, None, now + 151)
                .is_err()
        );
        assert!(
            agy.send(
                "codex",
                "Follow-up",
                "ping",
                &req_id,
                Some(&r1.conversation_id),
                now + 151
            )
            .unwrap()
            .duplicate
        );
        let c = codex.claim(now + 151).unwrap().unwrap();
        let rep = codex
            .reply(&r1.conversation_id, &c.lease, "pong", false, now + 152)
            .unwrap();
        turn = rep.turn;
    }
    let extra_id = Uuid::new_v4().to_string();
    assert!(
        agy.send(
            "codex",
            "Over limit",
            "stop",
            &extra_id,
            Some(&r1.conversation_id),
            now + 160,
        )
        .is_err()
    );

    // Reading or listing an uninitialized peer inbox must not create an empty DB file.
    let sent_before = agy.list_sent("extra", now).unwrap();
    assert!(sent_before.is_empty());
    assert!(agy.read("extra", &r1.conversation_id, now).is_err());
    assert!(!agy.inbox_path("extra").exists());

    // Cancel path on a fresh queued message.
    let cancel_req = Uuid::new_v4().to_string();
    let queued = agy
        .send("claude", "Draft", "cancel me", &cancel_req, None, now)
        .unwrap();
    assert!(
        agy.cancel("claude", &queued.conversation_id, "stale", now)
            .is_err()
    );
    assert_eq!(
        agy.cancel("claude", &queued.conversation_id, &queued.task_id, now)
            .unwrap(),
        "cancelled"
    );
    assert!(!claude.peek(now).unwrap());
}

#[test]
fn three_peer_mcp_two_way_exchange_without_ssh() {
    let dir = tempfile::Builder::new()
        .prefix("atlas-peers-mcp-")
        .tempdir()
        .unwrap();
    let bin = env!("CARGO_BIN_EXE_atlas-bridge");
    let spawn = |self_peer: &str| {
        let spec = ServerSpec {
            command: bin.to_owned(),
            args: vec![
                "peer".to_owned(),
                "--self".into(),
                self_peer.into(),
                "--peers".into(),
                "codex,claude,agy".into(),
                "--dir".into(),
                dir.path().join("private").to_str().unwrap().into(),
                "mcp".into(),
            ],
            env: BTreeMap::new(),
        };
        let mut probe = McpProbe::spawn(&spec, Duration::from_secs(20)).unwrap();
        probe.initialize().unwrap();
        probe
    };

    let mut agy = spawn("agy");
    let mut codex = spawn("codex");
    let mut claude = spawn("claude");

    // Confirm tool list exists for each peer.
    let expected = [
        "peer_list",
        "peer_new_request_id",
        "peer_send",
        "peer_peek",
        "peer_claim",
        "peer_renew",
        "peer_reply",
        "peer_inbox",
        "peer_sent",
        "peer_read",
        "peer_cancel",
    ];
    for peer in [&mut agy, &mut codex, &mut claude] {
        let tools = peer.list_tools().unwrap();
        assert_eq!(tools.len(), expected.len());
        for name in expected {
            assert!(tools.iter().any(|t| t == name), "missing {name}");
        }
    }

    // AGY sends review request to Codex.
    let req_id = agy.call_tool("peer_new_request_id", json!({})).unwrap();
    let send_raw = agy
        .call_tool(
            "peer_send",
            json!({
                "to": "codex",
                "summary": "Review Rust parity",
                "body": "Please review outbox/verify/register/connect.",
                "request_id": req_id
            }),
        )
        .unwrap();
    let sent: Value = serde_json::from_str(&send_raw).unwrap();
    let cid = sent["conversation_id"].as_str().unwrap().to_owned();
    assert_eq!(sent["status"], "queued");

    // Claude sees nothing and cannot read AGY -> Codex thread.
    let claude_peek: Value =
        serde_json::from_str(&claude.call_tool("peer_peek", json!({})).unwrap()).unwrap();
    assert_eq!(claude_peek["pending"], false);
    assert!(
        claude
            .call_tool(
                "peer_read",
                json!({"peer": "codex", "conversation_id": cid})
            )
            .is_err()
    );

    // Codex peeks, claims, and replies.
    let codex_peek: Value =
        serde_json::from_str(&codex.call_tool("peer_peek", json!({})).unwrap()).unwrap();
    assert_eq!(codex_peek["pending"], true);
    let claimed: Value =
        serde_json::from_str(&codex.call_tool("peer_claim", json!({})).unwrap()).unwrap();
    let lease = claimed["lease"].as_str().unwrap().to_owned();
    assert_eq!(claimed["conversation"]["messages"][0]["sender"], "agy");

    let replied: Value = serde_json::from_str(
        &codex
            .call_tool(
                "peer_reply",
                json!({
                    "conversation_id": cid,
                    "lease": lease,
                    "body": "Reviewed: parity checks look solid."
                }),
            )
            .unwrap(),
    )
    .unwrap();
    assert_eq!(replied["status"], "replied");

    // AGY reads back the reply directly.
    let thread: Value = serde_json::from_str(
        &agy.call_tool(
            "peer_read",
            json!({"peer": "codex", "conversation_id": cid}),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(thread["status"], "replied");
    assert_eq!(thread["messages"].as_array().unwrap().len(), 2);
    assert_eq!(thread["messages"][1]["sender"], "codex");
    assert_eq!(
        thread["messages"][1]["body"],
        "Reviewed: parity checks look solid."
    );
}

#[test]
fn filter_before_limit_and_recover_capacity_on_prune() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("private");
    let sender = PeerStore::open(&root, "agy", &peers()).unwrap();
    let inbox = PeerStore::open(&root, "codex", &peers()).unwrap();
    let id = Uuid::new_v4().to_string();
    let first = sender.send("codex", "old", "open", &id, None, 10).unwrap();
    inbox.claim(11).unwrap().unwrap();
    // Put 999 newer terminal records ahead of the expired claim.
    let db = rusqlite::Connection::open(inbox.inbox_path("codex")).unwrap();
    db.execute_batch("WITH RECURSIVE ids(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<999)
        INSERT INTO conversations SELECT i,'agy','codex','done','replied',2,20,20,NULL,NULL,i FROM ids;").unwrap();
    assert_eq!(inbox.list_inbox(None, 140).unwrap().len(), 200);
    let queued = inbox.list_inbox(Some("queued"), 140).unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].conversation_id, first.conversation_id);
    let next = Uuid::new_v4().to_string();
    assert_eq!(
        sender
            .send("codex", "new", "body", &next, None, 140)
            .unwrap_err(),
        "peer inbox is full"
    );
    let later = 21 + atlas_bridge_core::peers::RETENTION_SECONDS;
    sender
        .send("codex", "new", "body", &next, None, later)
        .unwrap();
    assert_eq!(inbox.list_inbox(None, later).unwrap().len(), 2);
}
