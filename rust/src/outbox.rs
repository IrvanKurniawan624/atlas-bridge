//! Private per-agent durable completion outbox backed by SQLite.
//!
//! No network, scheduling, or agent actions occur on import or open.
//! `Outbox::add` records only terminal completion events with controlled
//! category slugs. `Outbox::flush` invokes the caller's publisher callback
//! with one six-field `Report` and requires `true` to mark delivery confirmed.
use crate::{Result, queue::valid_id};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

pub const VALID_SOURCES: [&str; 4] = ["atlas", "telegram", "manual", "scheduled"];
pub const VALID_STATUSES: [&str; 4] = ["completed", "failed", "cancelled", "blocked"];
pub const MAX_RUN_ID_LEN: usize = 256;
pub const MAX_FUTURE_SKEW_SECONDS: i64 = 300;
pub const LEASE_SECONDS: i64 = 120;
pub const MAX_FLUSH_LIMIT: i64 = 32;

const SCHEMA_SQL: &str = "CREATE TABLE IF NOT EXISTS reports (
    task_id TEXT PRIMARY KEY,
    task TEXT,
    requested_by TEXT,
    scope TEXT,
    status TEXT,
    ts INTEGER,
    attempts INTEGER DEFAULT 0,
    due INTEGER DEFAULT 0,
    lease TEXT,
    sent INTEGER
)";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub task_id: String,
    pub task: String,
    pub requested_by: String,
    pub scope: String,
    pub status: String,
    pub ts: i64,
}

pub fn valid_category(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 48 || !bytes[0].is_ascii_lowercase() {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-')
}

pub fn blocked_as_failed_agents() -> Result<Vec<String>> {
    let raw = match env::var("ATLAS_OUTBOX_BLOCKED_AS_FAILED_AGENTS") {
        Ok(value) => value,
        Err(env::VarError::NotPresent) => return Ok(Vec::new()),
        Err(_) => return Err("invalid configuration"),
    };
    let mut agents = Vec::new();
    for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if !valid_id(part) {
            return Err("invalid worker agent ID");
        }
        if !agents.iter().any(|existing| existing == part) {
            agents.push(part.to_owned());
        }
    }
    Ok(agents)
}

fn check_private_dir(dir: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .recursive(true)
        .create(dir)
        .map_err(|_| "outbox directory unavailable")?;
    let meta = fs::symlink_metadata(dir).map_err(|_| "outbox directory unavailable")?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("use a private local state directory");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != nix::unistd::geteuid().as_raw() || meta.mode() & 0o077 != 0 {
            return Err("use a private local state directory");
        }
    }
    Ok(())
}

fn check_not_symlink(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err("refusing linked state"),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(_) => Err("outbox state unavailable"),
    }
}

fn digest_hex32(source: &str, run_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(source.as_bytes());
    hasher.update([0u8]);
    hasher.update(run_id.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(32);
    for byte in &digest[..16] {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub struct Outbox {
    path: PathBuf,
    agent: String,
    blocked_as_failed: bool,
}

impl Outbox {
    pub fn open(dir: &Path, agent: &str, blocked_as_failed: Option<bool>) -> Result<Self> {
        if !valid_id(agent) {
            return Err("invalid agent ID");
        }
        check_private_dir(dir)?;
        let path = dir.join(format!("{agent}.db"));
        check_not_symlink(&path)?;
        let blocked_as_failed = match blocked_as_failed {
            Some(flag) => flag,
            None => blocked_as_failed_agents()?.iter().any(|id| id == agent),
        };
        let outbox = Self {
            path,
            agent: agent.to_owned(),
            blocked_as_failed,
        };
        let db = outbox.connect()?;
        db.execute_batch(SCHEMA_SQL)
            .map_err(|_| "outbox initialization failed")?;
        Ok(outbox)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn connect(&self) -> Result<Connection> {
        let db = Connection::open(&self.path).map_err(|_| "outbox open failed")?;
        db.busy_timeout(Duration::from_secs(3))
            .map_err(|_| "outbox open failed")?;
        db.pragma_update(None, "synchronous", "FULL")
            .map_err(|_| "outbox open failed")?;
        Ok(db)
    }

    /// Record a terminal task event idempotently; reject conflicting metadata.
    pub fn add(
        &self,
        source: &str,
        run_id: &str,
        category: &str,
        status: &str,
        ts: i64,
        now: i64,
    ) -> Result<String> {
        if !VALID_SOURCES.contains(&source) {
            return Err("invalid source");
        }
        if run_id.trim().is_empty() || run_id.chars().count() > MAX_RUN_ID_LEN {
            return Err("missing stable run ID");
        }
        if !valid_category(category) {
            return Err("use a safe category");
        }
        if !VALID_STATUSES.contains(&status) {
            return Err("terminal outcome required");
        }
        if ts <= 0 || ts > now.saturating_add(MAX_FUTURE_SKEW_SECONDS) {
            return Err("original Unix completion time required");
        }
        let task_id = format!("{}-{source}-{}", self.agent, digest_hex32(source, run_id));
        let rewrite_blocked = status == "blocked" && self.blocked_as_failed;
        let label = if rewrite_blocked {
            format!("{category} (blocked)")
        } else {
            category.to_owned()
        };
        let stored_status = if rewrite_blocked { "failed" } else { status };
        let expected = Report {
            task_id: task_id.clone(),
            task: label,
            requested_by: source.to_owned(),
            scope: category.to_owned(),
            status: stored_status.to_owned(),
            ts,
        };

        let mut db = self.connect()?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "outbox write failed")?;
        tx.execute(
            "INSERT OR IGNORE INTO reports(task_id,task,requested_by,scope,status,ts) \
             VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                expected.task_id,
                expected.task,
                expected.requested_by,
                expected.scope,
                expected.status,
                expected.ts
            ],
        )
        .map_err(|_| "outbox write failed")?;
        let prior: Report = tx
            .query_row(
                "SELECT task_id,task,requested_by,scope,status,ts FROM reports WHERE task_id=?1",
                params![expected.task_id],
                |row| {
                    Ok(Report {
                        task_id: row.get(0)?,
                        task: row.get(1)?,
                        requested_by: row.get(2)?,
                        scope: row.get(3)?,
                        status: row.get(4)?,
                        ts: row.get(5)?,
                    })
                },
            )
            .map_err(|_| "outbox read failed")?;
        tx.commit().map_err(|_| "outbox write failed")?;
        if prior != expected {
            return Err("same run ID has conflicting metadata");
        }
        Ok(task_id)
    }

    fn claim(&self, now: i64) -> Result<Option<(String, Report)>> {
        let token = Uuid::new_v4().simple().to_string();
        let mut db = self.connect()?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "outbox claim failed")?;
        let row = tx
            .query_row(
                "SELECT task_id,task,requested_by,scope,status,ts FROM reports \
                 WHERE sent IS NULL AND due<=?1 ORDER BY due,ts LIMIT 1",
                params![now],
                |row| {
                    Ok(Report {
                        task_id: row.get(0)?,
                        task: row.get(1)?,
                        requested_by: row.get(2)?,
                        scope: row.get(3)?,
                        status: row.get(4)?,
                        ts: row.get(5)?,
                    })
                },
            )
            .optional()
            .map_err(|_| "outbox claim failed")?;
        let Some(report) = row else {
            return Ok(None);
        };
        tx.execute(
            "UPDATE reports SET due=?1,lease=?2,attempts=attempts+1 WHERE task_id=?3",
            params![now.saturating_add(LEASE_SECONDS), token, report.task_id],
        )
        .map_err(|_| "outbox claim failed")?;
        tx.commit().map_err(|_| "outbox claim failed")?;
        Ok(Some((token, report)))
    }

    /// Attempt bounded delivery for due events; return count confirmed sent.
    pub fn flush(
        &self,
        mut publish: impl FnMut(&Report) -> bool,
        limit: i64,
        now_fn: impl Fn() -> i64,
    ) -> Result<usize> {
        let mut sent = 0usize;
        let max_items = limit.clamp(0, MAX_FLUSH_LIMIT);
        for _ in 0..max_items {
            let Some((token, report)) = self.claim(now_fn())? else {
                break;
            };
            let ok = publish(&report);
            let now = now_fn();
            let db = self.connect()?;
            if ok {
                sent += db
                    .execute(
                        "UPDATE reports SET sent=?1, lease=NULL WHERE task_id=?2 AND lease=?3",
                        params![now, report.task_id, token],
                    )
                    .map_err(|_| "outbox update failed")?;
            } else {
                db.execute(
                    "UPDATE reports SET lease=NULL,\
                     due=?1+min(900,30*(1<<min(attempts-1,5))) \
                     WHERE task_id=?2 AND lease=?3",
                    params![now, report.task_id, token],
                )
                .map_err(|_| "outbox update failed")?;
            }
        }
        Ok(sent)
    }

    /// Return number of events not yet confirmed sent.
    pub fn pending(&self) -> Result<i64> {
        let db = self.connect()?;
        db.query_row(
            "SELECT count(*) FROM reports WHERE sent IS NULL",
            [],
            |row| row.get(0),
        )
        .map_err(|_| "outbox read failed")
    }
}
