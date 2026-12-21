//! Experimental local endpoint. Agent, role and queue root must come from a trusted launcher.
use atlas_bridge_core::rpc;
use serde_json::Value;
use std::{env, io, path::PathBuf, process::ExitCode};

fn run(mut args: env::ArgsOs) -> Result<Value, &'static str> {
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
    if root.as_os_str().is_empty()
        || args.next().is_some()
        || env::var_os("SSH_ORIGINAL_COMMAND").is_some_and(|s| !s.is_empty())
    {
        return Err("invalid arguments");
    }
    let raw = rpc::request(io::stdin().lock())?;
    rpc::configured(|protocol| protocol.dispatch(&root, &agent, &role, &raw))
}

pub fn execute(args: std::env::ArgsOs) -> ExitCode {
    let _deadline = rpc::deadline(20);
    rpc::print_response(rpc::envelope(run(args), "Request rejected"))
}
