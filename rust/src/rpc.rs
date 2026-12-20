//! Shared bounded RPC framing and trusted launcher settings.
use crate::{
    Protocol, Result,
    queue::{MAX_REQUEST_BYTES, valid_id},
};
use serde_json::{Value, json};
use std::{env, io::BufRead, path::PathBuf, process::ExitCode, sync::mpsc, thread, time::Duration};

pub const MAX_RESPONSE_BYTES: usize = 524288;

pub fn setting(key: &str, default: &str) -> Result<String> {
    match env::var(key) {
        Ok(value) if !value.trim().is_empty() => Ok(value.trim().to_owned()),
        Ok(_) | Err(env::VarError::NotPresent) => Ok(default.to_owned()),
        Err(_) => Err("invalid configuration"),
    }
}

pub fn configured<T>(run: impl FnOnce(&Protocol<'_>) -> Result<T>) -> Result<T> {
    let controller = setting("ATLAS_AGENT_ID", "atlas-client")?;
    let names = setting("ATLAS_AGENTS", "alpha,beta,gamma,delta")?;
    let mut agents = Vec::new();
    for id in names.split(',').map(str::trim).filter(|id| !id.is_empty()) {
        if !valid_id(id) || agents.contains(&id) || id == controller {
            return Err("invalid configuration");
        }
        agents.push(id);
    }
    if !valid_id(&controller) || agents.is_empty() {
        return Err("invalid configuration");
    }
    run(&Protocol {
        controller: &controller,
        agents: &agents,
    })
}

pub fn queue_root() -> Result<PathBuf> {
    let root = PathBuf::from(setting("ATLAS_QUEUE_DIR", "")?);
    if !root.is_absolute() {
        return Err("explicit absolute queue directory required");
    }
    Ok(root)
}

pub fn line(input: impl BufRead, limit: usize) -> Result<Vec<u8>> {
    let mut raw = Vec::new();
    input
        .take(limit as u64 + 1)
        .read_until(b'\n', &mut raw)
        .map_err(|_| "read failed")?;
    if raw.is_empty() || raw.len() > limit {
        return Err("invalid frame size");
    }
    Ok(raw)
}

pub fn request(input: impl BufRead) -> Result<Vec<u8>> {
    let raw = line(input, MAX_REQUEST_BYTES)?;
    if !raw.trim_ascii_start().starts_with(b"{") {
        return Err("expected request object");
    }
    Ok(raw)
}

pub fn envelope(result: Result<Value>, error: &str) -> Value {
    match result {
        Ok(result) => json!({"ok":true,"result":result}),
        Err(_) => json!({"ok":false,"error":error}),
    }
}

pub fn print_response(response: Value) -> ExitCode {
    println!("{response}");
    if response["ok"] == true {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// A stuck queue lock or trickling peer must not pin a single-purpose process.
/// Dropping the sender cancels the deadline.
#[must_use]
pub fn deadline(seconds: u64) -> mpsc::Sender<()> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        if matches!(
            rx.recv_timeout(Duration::from_secs(seconds)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            std::process::exit(1);
        }
    });
    tx
}

pub fn now() -> chrono::DateTime<chrono::Utc> {
    let time = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now());
    chrono::DateTime::from_timestamp(time.timestamp(), 0).unwrap_or(time)
}

pub fn expand(path: &str) -> Result<PathBuf> {
    if path == "~" || path.starts_with("~/") || cfg!(windows) && path.starts_with("~\\") {
        return Ok(env::home_dir()
            .ok_or("home unavailable")?
            .join(path.get(2..).unwrap_or_default()));
    }
    Ok(PathBuf::from(path))
}
