//! Forced SSH gateway. Caller authentication belongs to sshd.
use atlas_bridge_core::rpc;
use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use std::{env, io, process::ExitCode};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<'a> {
    agent: String,
    #[serde(borrow)]
    request: &'a RawValue,
}

fn run(mut args: env::ArgsOs) -> Result<Value, &'static str> {
    if args.next().is_some() || env::var_os("SSH_ORIGINAL_COMMAND").is_some_and(|s| !s.is_empty()) {
        return Err("unexpected command");
    }
    let root = rpc::queue_root()?;
    let raw = rpc::request(io::stdin().lock())?;
    let msg: Envelope = serde_json::from_slice(&raw).map_err(|_| "invalid envelope")?;
    rpc::configured(|protocol| {
        protocol.dispatch(&root, &msg.agent, "atlas", msg.request.get().as_bytes())
    })
}

pub fn execute(args: std::env::ArgsOs) -> ExitCode {
    let _deadline = rpc::deadline(20);
    rpc::print_response(rpc::envelope(run(args), "Rejected by Atlas endpoint"))
}
