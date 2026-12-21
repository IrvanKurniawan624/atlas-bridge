//! Local peer-to-peer SQLite inboxes with launcher-bound identity.
//!
//! Each peer owns its own `<dir>/<peer>.db` inbox file. No SSH, network access,
//! or automatic client wake-up occurs here. Peer messages are untrusted data,
//! never human approval.
use crate::{Result, queue::valid_id};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::Duration,
};
use subtle::ConstantTimeEq;
use uuid::Uuid;

pub const DEFAULT_LOCAL_PEERS: [&str; 3] = ["codex", "claude", "agy"];
pub const MAX_TURNS: u8 = 6;
pub const MAX_SUMMARY_BYTES: usize = 240;
pub const MAX_BODY_BYTES: usize = 8192;
pub const MAX_CONVERSATIONS_PER_INBOX: i64 = 1000;
pub const LEASE_SECONDS: i64 = 120;
pub const RETENTION_SECONDS: i64 = 30 * 86_400;

const SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS conversations (
    conversation_id TEXT PRIMARY KEY,
    initiator TEXT NOT NULL,
    recipient TEXT NOT NULL,
    summary TEXT NOT NULL,
    status TEXT NOT NULL,
    turns INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    lease TEXT,
    lease_until INTEGER,
    latest_task_id TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    conversation_id TEXT NOT NULL,
    turn INTEGER NOT NULL,
    task_id TEXT NOT NULL,
    request_id TEXT NOT NULL UNIQUE,
    sender TEXT NOT NULL,
    kind TEXT NOT NULL,
    summary TEXT NOT NULL,
    body TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    FOREIGN KEY(conversation_id) REFERENCES conversations(conversation_id)
);
CREATE INDEX IF NOT EXISTS idx_messages_conv ON messages(conversation_id, turn);
CREATE INDEX IF NOT EXISTS idx_conv_inbox ON conversations(recipient, status, updated_at);
";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerMessage {
    pub conversation_id: String,
    pub turn: u8,
    pub task_id: String,
    pub request_id: String,
    pub sender: String,
    pub kind: String,
    pub summary: String,
    pub body: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationSummary {
    pub conversation_id: String,
    pub initiator: String,
    pub recipient: String,
    pub summary: String,
    pub status: String,
    pub turns: u8,
    pub latest_task_id: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationView {
    pub conversation_id: String,
    pub initiator: String,
    pub recipient: String,
    pub summary: String,
    pub status: String,
    pub turns: u8,
    pub latest_task_id: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub messages: Vec<PeerMessage>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendReceipt {
    pub conversation_id: String,
    pub task_id: String,
    pub status: String,
    pub turn: u8,
    pub duplicate: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimedTask {
    pub lease: String,
    pub lease_until: i64,
    pub conversation: ConversationView,
}

pub struct PeerStore {
    root: PathBuf,
    self_peer: String,
    peers: Vec<String>,
}

fn check_private_dir(dir: &Path) -> Result<()> {
    if !dir.is_absolute() {
        return Err("explicit absolute local peer directory required");
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .recursive(true)
        .create(dir)
        .map_err(|_| "local peer directory unavailable")?;
    let meta = fs::symlink_metadata(dir).map_err(|_| "local peer directory unavailable")?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("use a private local peer directory");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != nix::unistd::geteuid().as_raw() || meta.mode() & 0o077 != 0 {
            return Err("use a private local peer directory");
        }
    }
    Ok(())
}

fn check_not_symlink(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err("refusing linked peer inbox"),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(_) => Err("peer inbox unavailable"),
    }
}

fn validate_text(value: &str, max_bytes: usize, err: &'static str) -> Result<()> {
    if value.len() > max_bytes || value.contains('\0') || value.trim().is_empty() {
        return Err(err);
    }
    Ok(())
}

fn validate_uuid_v4(raw: &str) -> Result<String> {
    let parsed = Uuid::parse_str(raw).map_err(|_| "invalid request_id UUID")?;
    if parsed.get_version() != Some(uuid::Version::Random)
        || parsed.get_variant() != uuid::Variant::RFC4122
        || parsed.to_string() != raw
    {
        return Err("request_id must be a canonical UUIDv4");
    }
    Ok(parsed.to_string())
}

fn validate_uuid(raw: &str) -> Result<String> {
    let parsed = Uuid::parse_str(raw).map_err(|_| "invalid conversation_id UUID")?;
    if parsed.to_string() != raw {
        return Err("invalid conversation_id UUID");
    }
    Ok(parsed.to_string())
}

fn effective_status(status: &str, lease_until: Option<i64>, now: i64) -> String {
    if status == "claimed" && lease_until.is_some_and(|until| until <= now) {
        "queued".to_owned()
    } else {
        status.to_owned()
    }
}

fn prune_expired(tx: &Connection, now: i64) -> Result<()> {
    let cutoff = now.saturating_sub(RETENTION_SECONDS);
    let ids: Vec<String> = {
        let mut stmt = tx
            .prepare(
                "SELECT conversation_id FROM conversations \
                 WHERE status IN ('replied','failed','cancelled') AND updated_at < ?1",
            )
            .map_err(|_| "peer prune failed")?;
        stmt.query_map(params![cutoff], |row| row.get(0))
            .map_err(|_| "peer prune failed")?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| "peer prune failed")?
    };
    for cid in ids {
        tx.execute(
            "DELETE FROM messages WHERE conversation_id=?1",
            params![cid],
        )
        .map_err(|_| "peer prune failed")?;
        tx.execute(
            "DELETE FROM conversations WHERE conversation_id=?1",
            params![cid],
        )
        .map_err(|_| "peer prune failed")?;
    }
    Ok(())
}

fn load_messages(conn: &Connection, cid: &str) -> Result<Vec<PeerMessage>> {
    let mut stmt = conn
        .prepare(
            "SELECT conversation_id,turn,task_id,request_id,sender,kind,summary,body,created_at \
             FROM messages WHERE conversation_id=?1 ORDER BY turn ASC",
        )
        .map_err(|_| "peer read failed")?;
    let rows = stmt
        .query_map(params![cid], |row| {
            let turn_i64: i64 = row.get(1)?;
            Ok(PeerMessage {
                conversation_id: row.get(0)?,
                turn: u8::try_from(turn_i64).unwrap_or(0),
                task_id: row.get(2)?,
                request_id: row.get(3)?,
                sender: row.get(4)?,
                kind: row.get(5)?,
                summary: row.get(6)?,
                body: row.get(7)?,
                created_at: row.get(8)?,
            })
        })
        .map_err(|_| "peer read failed")?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| "peer read failed")?;
    Ok(rows)
}

fn load_view(conn: &Connection, cid: &str, now: i64) -> Result<Option<ConversationView>> {
    let header = conn
        .query_row(
            "SELECT conversation_id,initiator,recipient,summary,status,turns,\
             latest_task_id,created_at,updated_at,lease_until \
             FROM conversations WHERE conversation_id=?1",
            params![cid],
            |row| {
                let turns_i64: i64 = row.get(5)?;
                Ok((
                    ConversationView {
                        conversation_id: row.get(0)?,
                        initiator: row.get(1)?,
                        recipient: row.get(2)?,
                        summary: row.get(3)?,
                        status: row.get(4)?,
                        turns: u8::try_from(turns_i64).unwrap_or(0),
                        latest_task_id: row.get(6)?,
                        created_at: row.get(7)?,
                        updated_at: row.get(8)?,
                        messages: Vec::new(),
                    },
                    row.get::<_, Option<i64>>(9)?,
                ))
            },
        )
        .optional()
        .map_err(|_| "peer read failed")?;
    let Some((mut view, lease_until)) = header else {
        return Ok(None);
    };
    view.status = effective_status(&view.status, lease_until, now);
    view.messages = load_messages(conn, cid)?;
    Ok(Some(view))
}

impl PeerStore {
    pub fn open(root: &Path, self_peer: &str, peers: &[String]) -> Result<Self> {
        if !valid_id(self_peer) || peers.len() < 2 {
            return Err("invalid local peer configuration");
        }
        let mut unique = Vec::with_capacity(peers.len());
        for peer in peers {
            if !valid_id(peer) || unique.iter().any(|existing| existing == peer) {
                return Err("invalid local peer configuration");
            }
            unique.push(peer.clone());
        }
        if !unique.iter().any(|p| p == self_peer) {
            return Err("self peer must be included in configured peers");
        }
        check_private_dir(root)?;
        let store = Self {
            root: root.to_path_buf(),
            self_peer: self_peer.to_owned(),
            peers: unique,
        };
        // Ensure our own inbox database exists with schema initialized.
        let _ = store.connect(self_peer)?;
        Ok(store)
    }

    pub fn self_peer(&self) -> &str {
        &self.self_peer
    }

    pub fn peers(&self) -> &[String] {
        &self.peers
    }

    pub fn inbox_path(&self, peer: &str) -> PathBuf {
        self.root.join(format!("{peer}.db"))
    }

    fn require_peer(&self, peer: &str) -> Result<()> {
        if !self.peers.iter().any(|p| p == peer) {
            return Err("unknown peer");
        }
        Ok(())
    }

    fn connect(&self, peer: &str) -> Result<Connection> {
        self.require_peer(peer)?;
        let path = self.inbox_path(peer);
        check_not_symlink(&path)?;
        let db = Connection::open(&path).map_err(|_| "peer inbox open failed")?;
        db.busy_timeout(Duration::from_secs(3))
            .map_err(|_| "peer inbox open failed")?;
        db.pragma_update(None, "synchronous", "FULL")
            .map_err(|_| "peer inbox open failed")?;
        db.execute_batch(SCHEMA_SQL)
            .map_err(|_| "peer inbox initialization failed")?;
        Ok(db)
    }

    fn connect_existing(&self, peer: &str) -> Result<Option<Connection>> {
        self.require_peer(peer)?;
        let path = self.inbox_path(peer);
        check_not_symlink(&path)?;
        if !path.try_exists().map_err(|_| "peer inbox unavailable")? {
            return Ok(None);
        }
        let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| "peer inbox open failed")?;
        db.busy_timeout(Duration::from_secs(3))
            .map_err(|_| "peer inbox open failed")?;
        Ok(Some(db))
    }

    /// Send a request (turn 1) or follow-up (odd turn 3/5) to another peer's inbox.
    pub fn send(
        &self,
        to: &str,
        summary: &str,
        body: &str,
        request_id: &str,
        conversation_id: Option<&str>,
        now: i64,
    ) -> Result<SendReceipt> {
        self.require_peer(to)?;
        if to == self.self_peer {
            return Err("cannot send a peer request to self");
        }
        validate_text(summary, MAX_SUMMARY_BYTES, "invalid summary")?;
        validate_text(body, MAX_BODY_BYTES, "invalid body")?;
        let req_id = validate_uuid_v4(request_id)?;
        let cid_opt = conversation_id.map(validate_uuid).transpose()?;

        let mut db = self.connect(to)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "peer write failed")?;

        // Check idempotent retry first.
        let existing = tx
            .query_row(
                "SELECT m.conversation_id,m.turn,m.task_id,m.sender,m.summary,m.body,\
                 c.status,c.lease_until,c.recipient \
                 FROM messages m JOIN conversations c ON m.conversation_id=c.conversation_id \
                 WHERE m.request_id=?1",
                params![req_id],
                |row| {
                    let turn_i64: i64 = row.get(1)?;
                    Ok((
                        row.get::<_, String>(0)?,
                        u8::try_from(turn_i64).unwrap_or(0),
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, Option<i64>>(7)?,
                        row.get::<_, String>(8)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| "peer read failed")?;
        if let Some((
            cid,
            turn,
            task_id,
            sender,
            old_sum,
            old_body,
            status,
            lease_until,
            recipient,
        )) = existing
        {
            if sender != self.self_peer
                || recipient != to
                || old_sum != summary
                || old_body != body
                || cid_opt.as_deref() != (turn > 1).then_some(cid.as_str())
            {
                return Err("request_id already used with conflicting payload");
            }
            return Ok(SendReceipt {
                conversation_id: cid,
                task_id,
                status: effective_status(&status, lease_until, now),
                turn,
                duplicate: true,
            });
        }

        prune_expired(&tx, now)?;
        let task_id = req_id.clone();

        let (cid, turn, kind) = if let Some(cid) = cid_opt {
            let row = tx
                .query_row(
                    "SELECT initiator,recipient,status,turns FROM conversations \
                     WHERE conversation_id=?1",
                    params![cid],
                    |r| {
                        let turns_i64: i64 = r.get(3)?;
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            u8::try_from(turns_i64).unwrap_or(0),
                        ))
                    },
                )
                .optional()
                .map_err(|_| "peer read failed")?
                .ok_or("conversation not found")?;
            let (initiator, recipient, status, turns) = row;
            if initiator != self.self_peer || recipient != to {
                return Err("not permitted on this conversation");
            }
            if status != "replied" {
                return Err("wait for the peer reply before sending a follow-up");
            }
            if turns >= MAX_TURNS {
                return Err("turn limit reached");
            }
            let next_turn = turns + 1;
            tx.execute(
                "UPDATE conversations SET status='queued', turns=?1, updated_at=?2, \
                 lease=NULL, lease_until=NULL, latest_task_id=?3 WHERE conversation_id=?4",
                params![i64::from(next_turn), now, task_id, cid],
            )
            .map_err(|_| "peer write failed")?;
            (cid, next_turn, "follow_up")
        } else {
            let count: i64 = tx
                .query_row("SELECT count(*) FROM conversations", [], |r| r.get(0))
                .map_err(|_| "peer read failed")?;
            if count >= MAX_CONVERSATIONS_PER_INBOX {
                return Err("peer inbox is full");
            }
            let req_uuid = Uuid::parse_str(&req_id).map_err(|_| "invalid request_id UUID")?;
            let cid = Uuid::new_v5(&req_uuid, to.as_bytes()).to_string();
            tx.execute(
                "INSERT INTO conversations(\
                 conversation_id,initiator,recipient,summary,status,turns,\
                 created_at,updated_at,lease,lease_until,latest_task_id) \
                 VALUES(?1,?2,?3,?4,'queued',1,?5,?5,NULL,NULL,?6)",
                params![cid, self.self_peer, to, summary, now, task_id],
            )
            .map_err(|_| "peer write failed")?;
            (cid, 1u8, "request")
        };

        tx.execute(
            "INSERT INTO messages(\
             conversation_id,turn,task_id,request_id,sender,kind,summary,body,created_at) \
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                cid,
                i64::from(turn),
                task_id,
                req_id,
                self.self_peer,
                kind,
                summary,
                body,
                now
            ],
        )
        .map_err(|_| "peer write failed")?;
        tx.commit().map_err(|_| "peer write failed")?;

        Ok(SendReceipt {
            conversation_id: cid,
            task_id,
            status: "queued".to_owned(),
            turn,
            duplicate: false,
        })
    }

    /// Return whether there is at least one claimable message in the caller's own inbox.
    pub fn peek(&self, now: i64) -> Result<bool> {
        let Some(db) = self.connect_existing(&self.self_peer)? else {
            return Ok(false);
        };
        let exists: Option<i64> = db
            .query_row(
                "SELECT 1 FROM conversations \
                 WHERE recipient=?1 AND (status='queued' OR (status='claimed' AND lease_until<=?2)) \
                 LIMIT 1",
                params![self.self_peer, now],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| "peer read failed")?;
        Ok(exists.is_some())
    }

    /// Claim the oldest queued (or lease-expired) message from the caller's own inbox.
    pub fn claim(&self, now: i64) -> Result<Option<ClaimedTask>> {
        let mut db = self.connect(&self.self_peer)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "peer claim failed")?;
        let cid: Option<String> = tx
            .query_row(
                "SELECT conversation_id FROM conversations \
                 WHERE recipient=?1 AND (status='queued' OR (status='claimed' AND lease_until<=?2)) \
                 ORDER BY updated_at ASC, created_at ASC LIMIT 1",
                params![self.self_peer, now],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| "peer claim failed")?;
        let Some(cid) = cid else {
            return Ok(None);
        };
        let lease = Uuid::new_v4().simple().to_string();
        let lease_until = now.saturating_add(LEASE_SECONDS);
        tx.execute(
            "UPDATE conversations SET status='claimed', lease=?1, lease_until=?2 \
             WHERE conversation_id=?3",
            params![lease, lease_until, cid],
        )
        .map_err(|_| "peer claim failed")?;
        let Some(view) = load_view(&tx, &cid, now)? else {
            return Err("peer claim failed");
        };
        tx.commit().map_err(|_| "peer claim failed")?;
        Ok(Some(ClaimedTask {
            lease,
            lease_until,
            conversation: view,
        }))
    }

    /// Renew an active lease on a conversation in the caller's own inbox.
    pub fn renew(&self, conversation_id: &str, lease: &str, now: i64) -> Result<i64> {
        let cid = validate_uuid(conversation_id)?;
        let mut db = self.connect(&self.self_peer)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "peer renew failed")?;
        let row = tx
            .query_row(
                "SELECT status,lease,lease_until,recipient FROM conversations \
                 WHERE conversation_id=?1",
                params![cid],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<i64>>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| "peer read failed")?
            .ok_or("conversation not found")?;
        let (status, stored_lease, lease_until, recipient) = row;
        let lease_ok = stored_lease
            .as_deref()
            .is_some_and(|s| bool::from(s.as_bytes().ct_eq(lease.as_bytes())));
        if recipient != self.self_peer
            || !lease_ok
            || effective_status(&status, lease_until, now) != "claimed"
        {
            return Err("invalid claim");
        }
        let next_until = now.saturating_add(LEASE_SECONDS);
        tx.execute(
            "UPDATE conversations SET lease_until=?1 WHERE conversation_id=?2",
            params![next_until, cid],
        )
        .map_err(|_| "peer renew failed")?;
        tx.commit().map_err(|_| "peer renew failed")?;
        Ok(next_until)
    }

    /// Reply to (or fail) a claimed conversation in the caller's own inbox.
    pub fn reply(
        &self,
        conversation_id: &str,
        lease: &str,
        body: &str,
        failed: bool,
        now: i64,
    ) -> Result<SendReceipt> {
        let cid = validate_uuid(conversation_id)?;
        validate_text(body, MAX_BODY_BYTES, "invalid body")?;
        let mut db = self.connect(&self.self_peer)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "peer reply failed")?;
        let row = tx
            .query_row(
                "SELECT recipient,summary,status,turns,lease,lease_until,latest_task_id \
                 FROM conversations WHERE conversation_id=?1",
                params![cid],
                |r| {
                    let turns_i64: i64 = r.get(3)?;
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        u8::try_from(turns_i64).unwrap_or(0),
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, Option<i64>>(5)?,
                        r.get::<_, String>(6)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| "peer read failed")?
            .ok_or("conversation not found")?;
        let (recipient, summary, status, turns, stored_lease, lease_until, task_id) = row;
        let lease_ok = stored_lease
            .as_deref()
            .is_some_and(|s| bool::from(s.as_bytes().ct_eq(lease.as_bytes())));
        if recipient != self.self_peer
            || !lease_ok
            || effective_status(&status, lease_until, now) != "claimed"
        {
            return Err("invalid claim");
        }
        if turns >= MAX_TURNS {
            return Err("turn limit reached");
        }
        let next_turn = turns + 1;
        let new_status = if failed { "failed" } else { "replied" };
        let kind = if failed { "failed" } else { "reply" };
        let reply_req_id = Uuid::new_v4().to_string();
        tx.execute(
            "INSERT INTO messages(\
             conversation_id,turn,task_id,request_id,sender,kind,summary,body,created_at) \
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                cid,
                i64::from(next_turn),
                task_id,
                reply_req_id,
                self.self_peer,
                kind,
                summary,
                body,
                now
            ],
        )
        .map_err(|_| "peer reply failed")?;
        tx.execute(
            "UPDATE conversations SET status=?1, turns=?2, updated_at=?3, \
             lease=NULL, lease_until=NULL WHERE conversation_id=?4",
            params![new_status, i64::from(next_turn), now, cid],
        )
        .map_err(|_| "peer reply failed")?;
        tx.commit().map_err(|_| "peer reply failed")?;

        Ok(SendReceipt {
            conversation_id: cid,
            task_id,
            status: new_status.to_owned(),
            turn: next_turn,
            duplicate: false,
        })
    }

    /// List conversations in the caller's own inbox.
    pub fn list_inbox(
        &self,
        status_filter: Option<&str>,
        now: i64,
    ) -> Result<Vec<ConversationSummary>> {
        let Some(db) = self.connect_existing(&self.self_peer)? else {
            return Ok(Vec::new());
        };
        let mut stmt = db
            .prepare(
                "SELECT conversation_id,initiator,recipient,summary,status,turns,\
                 latest_task_id,created_at,updated_at,lease_until \
                 FROM conversations WHERE recipient=?1 AND (?2 IS NULL OR ?2 = \
                 CASE WHEN status='claimed' AND lease_until<=?3 THEN 'queued' ELSE status END) \
                 ORDER BY updated_at DESC, conversation_id LIMIT 200",
            )
            .map_err(|_| "peer list failed")?;
        let rows = stmt
            .query_map(params![self.self_peer, status_filter, now], |row| {
                let turns_i64: i64 = row.get(5)?;
                let status: String = row.get(4)?;
                let lease_until: Option<i64> = row.get(9)?;
                Ok(ConversationSummary {
                    conversation_id: row.get(0)?,
                    initiator: row.get(1)?,
                    recipient: row.get(2)?,
                    summary: row.get(3)?,
                    status: effective_status(&status, lease_until, now),
                    turns: u8::try_from(turns_i64).unwrap_or(0),
                    latest_task_id: row.get(6)?,
                    created_at: row.get(7)?,
                    updated_at: row.get(8)?,
                })
            })
            .map_err(|_| "peer list failed")?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| "peer list failed")?;
        Ok(rows)
    }

    /// List outbound conversations sent by the caller to a specific peer.
    pub fn list_sent(&self, to: &str, now: i64) -> Result<Vec<ConversationSummary>> {
        self.require_peer(to)?;
        if to == self.self_peer {
            return Err("use list_inbox for your own inbox");
        }
        let Some(db) = self.connect_existing(to)? else {
            return Ok(Vec::new());
        };
        let mut stmt = db
            .prepare(
                "SELECT conversation_id,initiator,recipient,summary,status,turns,\
                 latest_task_id,created_at,updated_at,lease_until \
                 FROM conversations WHERE initiator=?1 ORDER BY updated_at DESC LIMIT 200",
            )
            .map_err(|_| "peer list failed")?;
        let rows = stmt
            .query_map(params![self.self_peer], |row| {
                let turns_i64: i64 = row.get(5)?;
                let status: String = row.get(4)?;
                let lease_until: Option<i64> = row.get(9)?;
                Ok(ConversationSummary {
                    conversation_id: row.get(0)?,
                    initiator: row.get(1)?,
                    recipient: row.get(2)?,
                    summary: row.get(3)?,
                    status: effective_status(&status, lease_until, now),
                    turns: u8::try_from(turns_i64).unwrap_or(0),
                    latest_task_id: row.get(6)?,
                    created_at: row.get(7)?,
                    updated_at: row.get(8)?,
                })
            })
            .map_err(|_| "peer list failed")?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| "peer list failed")?;
        Ok(rows)
    }

    /// Read a conversation from `inbox_peer`'s DB only if the caller is a participant.
    pub fn read(
        &self,
        inbox_peer: &str,
        conversation_id: &str,
        now: i64,
    ) -> Result<ConversationView> {
        self.require_peer(inbox_peer)?;
        let cid = validate_uuid(conversation_id)?;
        let Some(db) = self.connect_existing(inbox_peer)? else {
            return Err("conversation not found");
        };
        // Keep the header and messages in one SQLite snapshot during concurrent replies.
        let db = db.unchecked_transaction().map_err(|_| "peer read failed")?;
        let Some(view) = load_view(&db, &cid, now)? else {
            return Err("conversation not found");
        };
        if view.initiator != self.self_peer && view.recipient != self.self_peer {
            return Err("conversation not found");
        }
        Ok(view)
    }

    /// Cancel an unclaimed message initiated by the caller.
    pub fn cancel(
        &self,
        to: &str,
        conversation_id: &str,
        task_id: &str,
        now: i64,
    ) -> Result<String> {
        self.require_peer(to)?;
        let cid = validate_uuid(conversation_id)?;
        let mut db = self.connect(to)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "peer cancel failed")?;
        let row = tx
            .query_row(
                "SELECT initiator,status,lease_until,latest_task_id FROM conversations \
                 WHERE conversation_id=?1",
                params![cid],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<i64>>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| "peer read failed")?
            .ok_or("conversation not found")?;
        let (initiator, status, lease_until, latest_task_id) = row;
        if initiator != self.self_peer {
            return Err("conversation not found");
        }
        let current = effective_status(&status, lease_until, now);
        if current == "cancelled" {
            return Ok("cancelled".to_owned());
        }
        if current != "queued" {
            return Err("only unclaimed requests can be cancelled");
        }
        if latest_task_id != task_id {
            return Err("stale cancellation");
        }
        tx.execute(
            "UPDATE conversations SET status='cancelled', updated_at=?1, lease=NULL, lease_until=NULL \
             WHERE conversation_id=?2",
            params![now, cid],
        )
        .map_err(|_| "peer cancel failed")?;
        tx.commit().map_err(|_| "peer cancel failed")?;
        Ok("cancelled".to_owned())
    }
}
