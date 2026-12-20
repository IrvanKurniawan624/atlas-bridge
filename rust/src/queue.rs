//! Single-operation queue RPC. Only a trusted launcher may select the role and agent.
use crate::{Event, Protocol, Result, instant};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use subtle::ConstantTimeEq;
use tempfile::Builder;
use uuid::Uuid;

pub const MAX_REQUEST_BYTES: usize = 65536;
const LEASE_SECONDS: f64 = 120.0;
const RETENTION_SECONDS: f64 = 30.0 * 86400.0;
const CORRUPT: &str = "corrupt queue entry";
const IO: &str = "queue storage error";

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Record {
    history: Vec<Event>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lease: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    until: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cancelled: Option<bool>,
}

#[derive(Deserialize)]
struct Query {
    op: String,
    #[serde(default, deserialize_with = "decode_event")]
    event: Option<Event>,
    conversation_id: Option<String>,
    task_id: Option<String>,
    lease: Option<String>,
}

// Serde's derived struct decoder also accepts positional arrays. Enforce
// object syntax and duplicate-key checks on the original nested JSON.
fn decode_event<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Event>, D::Error> {
    let raw = <&serde_json::value::RawValue>::deserialize(deserializer)?;
    Event::decode(raw.get().as_bytes())
        .map(Some)
        .map_err(serde::de::Error::custom)
}

struct Row {
    path: PathBuf,
    record: Record,
    created: DateTime<Utc>,
    status: String,
}

fn seconds(time: DateTime<Utc>) -> f64 {
    time.timestamp_micros() as f64 / 1_000_000.0
}

impl Record {
    fn last(&self) -> Result<&Event> {
        self.history.last().ok_or("unknown conversation")
    }

    fn load(path: &Path, agent: &str, controller: &str) -> Result<Self> {
        let metadata = path.symlink_metadata().map_err(|_| IO)?;
        if !metadata.is_file() || metadata.len() > 512 * 1024 {
            return Err(CORRUPT);
        }
        let mut record: Self =
            serde_json::from_slice(&fs::read(path).map_err(|_| IO)?).map_err(|_| CORRUPT)?;
        if record.history.is_empty()
            || record.history.len() > crate::MAX_TURNS as usize
            || record.lease.is_some() != record.until.is_some()
        {
            return Err(CORRUPT);
        }
        // Replay at each event's original timestamp so expired records remain readable.
        let protocol = Protocol {
            controller,
            agents: &[agent],
        };
        for event in std::mem::take(&mut record.history) {
            let sender = if record.history.len().is_multiple_of(2) {
                controller
            } else {
                agent
            };
            let created = instant(&event.created_at).map_err(|_| CORRUPT)?;
            if path.file_stem().and_then(|s| s.to_str()) != Some(&event.conversation_id)
                || !protocol
                    .receive(&mut record.history, event, sender, created)
                    .map_err(|_| CORRUPT)?
            {
                return Err(CORRUPT);
            }
        }
        Ok(record)
    }

    fn save(&self, path: &Path) -> Result<()> {
        let folder = path.parent().ok_or(IO)?;
        let mut temp = Builder::new()
            .prefix(".tmp-")
            .tempfile_in(folder)
            .map_err(|_| IO)?;
        serde_json::to_writer(&mut temp, self).map_err(|_| IO)?;
        temp.as_file().sync_all().map_err(|_| IO)?;
        temp.persist(path).map_err(|_| IO)?;
        #[cfg(unix)]
        File::open(folder)
            .and_then(|dir| dir.sync_all())
            .map_err(|_| IO)?;
        Ok(())
    }

    fn status(&self, controller: &str, now: DateTime<Utc>) -> Result<&str> {
        let last = self.last()?;
        Ok(if self.cancelled == Some(true) {
            "cancelled"
        } else if last.source != controller {
            &last.kind
        } else if instant(&last.expires_at)?.timestamp_micros() <= now.timestamp() * 1_000_000 {
            "expired"
        } else if self.until.is_some_and(|t| t > seconds(now)) {
            "claimed"
        } else {
            "pending"
        })
    }
}

fn listing(folder: &Path, agent: &str, controller: &str, now: DateTime<Utc>) -> Result<Vec<Row>> {
    let mut rows = Vec::new();
    for item in fs::read_dir(folder).map_err(|_| IO)? {
        let path = item.map_err(|_| IO)?.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let record = Record::load(&path, agent, controller)?;
        let status = record.status(controller, now)?.to_owned();
        if !matches!(status.as_str(), "pending" | "claimed") {
            let modified = path.metadata().and_then(|m| m.modified()).map_err(|_| IO)?;
            if seconds(modified.into()) < seconds(now) - RETENTION_SECONDS {
                fs::remove_file(path).map_err(|_| IO)?;
                continue;
            }
        }
        let created = instant(&record.last()?.created_at)?;
        rows.push(Row {
            path,
            record,
            created,
            status,
        });
    }
    rows.sort_by_key(|row| row.created);
    Ok(rows)
}

fn check_limits(rows: &[Row], existing: bool, event: &Event, now: f64) -> Result<()> {
    if !existing && rows.len() >= 1000 {
        return Err("queue full");
    }
    if rows
        .iter()
        .filter(|r| matches!(r.status.as_str(), "pending" | "claimed"))
        .count()
        >= 20
    {
        return Err("pending limit");
    }
    let mut recent = 0;
    for e in rows.iter().flat_map(|r| &r.record.history) {
        if e.source == event.source && seconds(instant(&e.created_at)?) > now - 60.0 {
            recent += 1;
        }
    }
    if recent >= 10 {
        return Err("rate limited");
    }
    if (seconds(instant(&event.created_at)?) - now).abs() >= 90.0 {
        return Err("stale request");
    }
    Ok(())
}

fn scan(
    folder: &Path,
    agent: &str,
    controller: &str,
    op: &str,
    now: DateTime<Utc>,
) -> Result<Value> {
    let rows = listing(folder, agent, controller, now)?;
    if op == "list" {
        let mut result = Vec::new();
        for row in &rows[rows.len().saturating_sub(50)..] {
            let first = &row.record.history[0];
            result.push(json!({"conversation_id":first.conversation_id,"summary":first.summary,"status":row.status}));
        }
        return Ok(Value::Array(result));
    }
    let claim_time = DateTime::<Utc>::from(SystemTime::now());
    let mut pending = None;
    for row in rows {
        if row.record.status(controller, claim_time)? == "pending" {
            pending = Some(row);
            break;
        }
    }
    if op == "peek" {
        return Ok(Value::Bool(pending.is_some()));
    }
    let Some(mut row) = pending else {
        return Ok(Value::Null);
    };
    let mut bytes = [0_u8; 24];
    getrandom::fill(&mut bytes).map_err(|_| "randomness unavailable")?;
    row.record.lease = Some(bytes.iter().map(|b| format!("{b:02x}")).collect());
    row.record.until = Some(seconds(claim_time) + LEASE_SECONDS);
    row.record.save(&row.path)?;
    Ok(json!({"lease":row.record.lease,"history":row.record.history}))
}

pub fn valid_id(s: &str) -> bool {
    s.len() <= 32
        && s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

impl Protocol<'_> {
    /// Run a bounded JSON query in a private root controlled by the launcher.
    pub fn dispatch(&self, root: &Path, agent: &str, role: &str, raw: &[u8]) -> Result<Value> {
        if !valid_id(agent)
            || !self.agents.contains(&agent)
            || agent == self.controller
            || !valid_id(self.controller)
        {
            return Err("invalid endpoint");
        }
        if raw.len() > MAX_REQUEST_BYTES || !raw.trim_ascii_start().starts_with(b"{") {
            return Err("invalid request");
        }
        let q: Query = serde_json::from_slice(raw).map_err(|_| "invalid request")?;
        let op = q.op.as_str();
        let (actor, destination) = match (role, op) {
            ("atlas", "send" | "read" | "list" | "cancel" | "health") => (self.controller, agent),
            ("worker", "claim" | "reply" | "renew" | "peek" | "health") => (agent, self.controller),
            _ => return Err("not permitted"),
        };
        let folder = root.join(agent);
        let mut dir = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.recursive(true).create(&folder).map_err(|_| IO)?;
        if !folder.symlink_metadata().map_err(|_| IO)?.is_dir() {
            return Err(IO);
        }
        let lock = File::options()
            .read(true)
            .append(true)
            .create(true)
            .open(folder.join(".lock"))
            .map_err(|_| IO)?;
        lock.lock().map_err(|_| IO)?;
        let now = DateTime::<Utc>::from(SystemTime::now());
        match op {
            "health" => return Ok(json!({"endpoint":agent,"role":role,"version":1})),
            "claim" | "list" | "peek" => return scan(&folder, agent, self.controller, op, now),
            _ => {}
        }
        let cid = q
            .event
            .as_ref()
            .map(|e| e.conversation_id.as_str())
            .or(q.conversation_id.as_deref())
            .ok_or("invalid conversation")?;
        if !Uuid::parse_str(cid).is_ok_and(|id| id.to_string() == cid) {
            return Err("invalid conversation");
        }
        let path = folder.join(format!("{cid}.json"));
        let existing = path.try_exists().map_err(|_| IO)?;
        let mut record = if existing {
            Record::load(&path, agent, self.controller)?
        } else {
            Record::default()
        };
        if op == "read" {
            return Ok(
                json!({"status":record.status(self.controller,now)?,"history":record.history}),
            );
        }
        if op == "cancel" {
            if !matches!(
                record.status(self.controller, now)?,
                "pending" | "cancelled"
            ) {
                return Err("only unclaimed requests can be cancelled");
            }
            if q.task_id.as_ref() != Some(&record.last()?.task_id) {
                return Err("stale cancellation");
            }
            record.cancelled = Some(true);
            record.save(&path)?;
            return Ok(json!({"status":"cancelled"}));
        }
        if record.cancelled == Some(true) {
            return Err("cancelled");
        }
        let clock = DateTime::from_timestamp(now.timestamp(), 0).ok_or("invalid clock")?;
        if op == "reply" {
            let event = q.event.as_ref().ok_or("missing event")?;
            self.validate(event, actor, clock)?;
            if record.history.contains(event) {
                return Ok(json!({"status":record.status(self.controller,now)?,"duplicate":true}));
            }
        }
        if matches!(op, "reply" | "renew") {
            let token_ok = record
                .lease
                .as_deref()
                .zip(q.lease.as_deref())
                .is_some_and(|(a, b)| bool::from(a.as_bytes().ct_eq(b.as_bytes())));
            if !token_ok || record.status(self.controller, now)? != "claimed" {
                return Err("invalid claim");
            }
            if op == "renew" {
                record.until = Some(seconds(now) + LEASE_SECONDS);
                record.save(&path)?;
                return Ok(json!({"status":"claimed"}));
            }
        }
        let event = q.event.ok_or("missing event")?;
        if event.target_agent != destination {
            return Err("wrong destination");
        }
        if !self.receive(&mut record.history, event, actor, clock)? {
            return Ok(json!({"status":record.status(self.controller,now)?,"duplicate":true}));
        }
        if role == "atlas" {
            let rows = listing(&folder, agent, self.controller, now)?;
            check_limits(&rows, existing, record.last()?, seconds(now))?;
        }
        let updated = Record {
            history: record.history,
            ..Record::default()
        };
        updated.save(&path)?;
        Ok(json!({"status":updated.status(self.controller,now)?,"duplicate":false}))
    }
}
