//! Experimental local endpoint. Agent, role and queue root must come from a trusted launcher.
#![forbid(unsafe_code)]
use atlas_bridge_core::{
    Protocol,
    queue::{MAX_REQUEST_BYTES, valid_id},
};
use serde_json::{Value, json};
use std::{
    env,
    io::{self, BufRead, Read},
    path::PathBuf,
    process::ExitCode,
};

fn run() -> Result<Value, &'static str> {
    let mut args = env::args_os().skip(1);
    let agent = args
        .next()
        .and_then(|s| s.into_string().ok())
        .ok_or("agent")?;
    let role = args
        .next()
        .and_then(|s| s.into_string().ok())
        .ok_or("role")?;
    if args.next().as_deref() != Some("--queue-dir".as_ref()) {
        return Err("missing queue directory");
    }
    let root = PathBuf::from(args.next().ok_or("missing queue directory")?);
    if root.as_os_str().is_empty() || args.next().is_some() {
        return Err("invalid arguments");
    }
    let setting = |key, default: &str| match env::var(key) {
        Ok(value) if !value.trim().is_empty() => Ok(value.trim().to_owned()),
        Ok(_) | Err(env::VarError::NotPresent) => Ok(default.to_owned()),
        Err(_) => Err("invalid configuration"),
    };
    let controller = setting("ATLAS_AGENT_ID", "atlas-client")?;
    let names = setting("ATLAS_AGENTS", "alpha,beta,gamma,delta")?;
    let mut agents = Vec::new();
    for id in names.split(',').map(str::trim).filter(|id| !id.is_empty()) {
        if !valid_id(id) || agents.contains(&id) || id == controller {
            return Err("invalid configuration");
        }
        agents.push(id);
    }
    let mut buf = Vec::new();
    io::stdin()
        .lock()
        .take(MAX_REQUEST_BYTES as u64 + 1)
        .read_until(b'\n', &mut buf)
        .map_err(|_| "read failed")?;
    Protocol {
        controller: &controller,
        agents: &agents,
    }
    .dispatch(&root, &agent, &role, &buf)
}

fn main() -> ExitCode {
    match run() {
        Ok(result) => {
            println!("{}", json!({"ok":true,"result":result}));
            ExitCode::SUCCESS
        }
        Err(_) => {
            println!("{}", json!({"ok":false,"error":"Request rejected"}));
            ExitCode::FAILURE
        }
    }
}
