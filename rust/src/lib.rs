//! Protocol v1. Callers authenticate the sender and own durable storage and locking.
#![forbid(unsafe_code)]

use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

type Result<T> = std::result::Result<T, &'static str>;
const MAX_TURNS: u8 = 6;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    version: u8,
    event_id: String,
    task_id: String,
    conversation_id: String,
    // Required on the wire, even when null.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    parent_task_id: Option<String>,
    source: String,
    target_agent: String,
    runtime: String,
    #[serde(rename = "type")]
    kind: String,
    turn: u8,
    max_turns: u8,
    created_at: String,
    expires_at: String,
    idempotency_key: String,
    summary: String,
    body: String,
}

impl Event {
    /// Decode an untrusted JSON object without echoing its contents in errors.
    /// The caller must still validate it against the authenticated sender.
    pub fn decode(input: &[u8]) -> Result<Self> {
        if !input.trim_ascii_start().starts_with(b"{") {
            return Err("expected event object");
        }
        serde_json::from_slice(input).map_err(|_| "malformed event")
    }
}

pub struct Protocol<'a> {
    pub controller: &'a str,
    pub agents: &'a [&'a str],
}

pub struct Message<'a> {
    pub agent: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub runtime: &'a str,
    pub summary: &'a str,
    pub body: &'a str,
}

fn instant(value: &str) -> Result<DateTime<Utc>> {
    if value.len() > 35 {
        return Err("invalid timestamp");
    }
    let parsed = DateTime::parse_from_rfc3339(value).map_err(|_| "invalid timestamp")?;
    // Match Python datetime.fromisoformat: reject leap seconds (:60).
    if parsed.timestamp_subsec_nanos() >= 1_000_000_000 {
        return Err("invalid timestamp");
    }
    Ok(parsed.to_utc())
}

impl Protocol<'_> {
    pub fn validate(&self, e: &Event, sender: &str, now: DateTime<Utc>) -> Result<()> {
        if e.version != 1 {
            return Err("unsupported version");
        }
        for id in [&e.event_id, &e.task_id, &e.conversation_id]
            .into_iter()
            .chain(&e.parent_task_id)
        {
            if !Uuid::parse_str(id).is_ok_and(|u| u.to_string() == *id) {
                return Err("invalid identifier");
            }
        }
        let control = sender == self.controller;
        if sender != e.source || (!control && !self.agents.contains(&sender)) {
            return Err("sender mismatch");
        }
        let valid_target = if control {
            self.agents.contains(&e.target_agent.as_str())
        } else {
            e.target_agent == self.controller
        };
        if !valid_target {
            return Err("wrong target");
        }
        if !matches!(
            (control, e.kind.as_str()),
            (true, "request" | "handover") | (false, "response" | "failed")
        ) {
            return Err("unsupported event");
        }
        if e.max_turns != MAX_TURNS || !(1..=MAX_TURNS).contains(&e.turn) {
            return Err("turn limit");
        }
        if e.turn % 2 != u8::from(control) {
            return Err("out of sequence");
        }
        if e.idempotency_key != format!("{}:{}", e.task_id, e.turn) {
            return Err("invalid retry key");
        }
        let start = instant(&e.created_at)?;
        let end = instant(&e.expires_at)?;
        if start - now > TimeDelta::seconds(30)
            || now >= end
            || start >= end
            || end - start > TimeDelta::hours(24)
        {
            return Err("expired or invalid time");
        }
        for (val, cap, error) in [
            (&e.runtime, 60, "invalid runtime"),
            (&e.summary, 240, "invalid summary"),
            (&e.body, 8192, "invalid body"),
        ] {
            if val.len() > cap
                || val.contains('\0')
                || val
                    .trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
                    .is_empty()
            {
                return Err(error);
            }
        }
        Ok(())
    }

    /// Construct the next turn using the same peer and original expiry.
    pub fn make(
        &self,
        previous: Option<&Event>,
        msg: Message<'_>,
        now: DateTime<Utc>,
    ) -> Result<Event> {
        let (turn, peer, conversation_id, expires_at) = if let Some(prev) = previous {
            self.validate(prev, &prev.source, now)?;
            if prev.kind == "failed" {
                return Err("failed conversation requires review");
            }
            let peer = if prev.source == self.controller {
                &prev.target_agent
            } else {
                &prev.source
            };
            (
                prev.turn + 1,
                peer.as_str(),
                prev.conversation_id.clone(),
                prev.expires_at.clone(),
            )
        } else {
            let peer = msg
                .agent
                .or_else(|| self.agents.first().copied())
                .ok_or("missing agent")?;
            (
                1,
                peer,
                Uuid::new_v4().to_string(),
                (now + TimeDelta::hours(2)).to_rfc3339_opts(SecondsFormat::AutoSi, false),
            )
        };
        if msg.agent.is_some_and(|agent| agent != peer) {
            return Err("cannot change recipient");
        }
        let (source, target, kind, task, parent) = if turn % 2 == 1 {
            (
                self.controller,
                peer,
                "request",
                Uuid::new_v4().to_string(),
                previous.map(|p| p.task_id.clone()),
            )
        } else {
            let prev = previous.ok_or("missing parent")?;
            (
                peer,
                self.controller,
                "response",
                prev.task_id.clone(),
                prev.parent_task_id.clone(),
            )
        };
        let event = Event {
            version: 1,
            event_id: Uuid::new_v4().to_string(),
            idempotency_key: format!("{task}:{turn}"),
            task_id: task,
            parent_task_id: parent,
            conversation_id,
            source: source.into(),
            target_agent: target.into(),
            kind: msg.kind.unwrap_or(kind).into(),
            turn,
            max_turns: MAX_TURNS,
            created_at: now.to_rfc3339_opts(SecondsFormat::AutoSi, false),
            expires_at,
            runtime: msg.runtime.into(),
            summary: msg.summary.into(),
            body: msg.body.into(),
        };
        self.validate(&event, source, now)?;
        Ok(event)
    }

    /// Append to a previously validated history. Exact retries return Ok(false).
    pub fn receive(
        &self,
        history: &mut Vec<Event>,
        event: Event,
        sender: &str,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        self.validate(&event, sender, now)?;
        for old in history.iter() {
            if old.event_id == event.event_id || old.idempotency_key == event.idempotency_key {
                return if *old == event {
                    Ok(false)
                } else {
                    Err("conflicting retry")
                };
            }
        }
        if usize::from(event.turn) != history.len() + 1 {
            return Err("missing or concurrent turn");
        }
        if let Some(prev) = history.last() {
            if prev.kind == "failed" {
                return Err("conversation stopped");
            }
            if event.conversation_id != prev.conversation_id || event.expires_at != prev.expires_at
            {
                return Err("thread mismatch");
            }
            if event.source != prev.target_agent || event.target_agent != prev.source {
                return Err("wrong agent");
            }
            if sender == self.controller {
                if event.parent_task_id.as_ref() != Some(&prev.task_id)
                    || history.iter().any(|old| old.task_id == event.task_id)
                {
                    return Err("bad follow-up");
                }
            } else if event.task_id != prev.task_id || event.parent_task_id != prev.parent_task_id {
                return Err("wrong reply");
            }
        } else if event.parent_task_id.is_some() {
            return Err("missing parent");
        }
        history.push(event);
        Ok(true)
    }
}

pub mod mcp_check;
pub mod outbox;
pub mod peers;
pub mod queue;
pub mod rpc;
pub mod ssh;
#[cfg(target_os = "linux")]
pub mod workers;
