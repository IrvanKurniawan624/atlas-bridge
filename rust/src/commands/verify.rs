//! Isolated lifecycle verification for Atlas Bridge.
//!
//! Default mode (`--mode local`) runs strictly in a temporary directory with
//! synthetic data and never contacts SSH, live queues, or user configuration files.

use atlas_bridge_core::{
    Event, Message, Protocol,
    mcp_check::{McpProbe, check_tools, load_server_config},
    rpc,
};
use clap::{Parser, ValueEnum};
use serde_json::{Value, json};
use std::{path::PathBuf, process::ExitCode, time::Duration};

#[derive(Copy, Clone, ValueEnum)]
enum Mode {
    Local,
    #[value(name = "mcp-stdio")]
    McpStdio,
}

#[derive(Copy, Clone, ValueEnum)]
enum Format {
    Toml,
    Json,
}

#[derive(Parser)]
struct Args {
    /// Verification mode (default: local synthetic lifecycle).
    #[arg(long, value_enum, default_value_t = Mode::Local)]
    mode: Mode,
    /// Config path (required only for --mode mcp-stdio).
    #[arg(long)]
    config: Option<PathBuf>,
    /// Config format for --mode mcp-stdio.
    #[arg(long, value_enum, default_value_t = Format::Json)]
    format: Format,
    /// Server key name for --mode mcp-stdio.
    #[arg(long, default_value = "atlas")]
    server_name: String,
}

fn dispatch(
    p: &Protocol<'_>,
    root: &std::path::Path,
    agent: &str,
    role: &str,
    query: Value,
) -> Result<Value, &'static str> {
    p.dispatch(root, agent, role, query.to_string().as_bytes())
}

fn verify_local() -> Result<Vec<String>, &'static str> {
    let dir = tempfile::Builder::new()
        .prefix("atlas-verify-")
        .tempdir()
        .map_err(|_| "failed to create temp directory")?;
    let root = dir.path();

    rpc::configured(|p| {
        let mut verified = Vec::with_capacity(p.agents.len());
        for &agent in p.agents {
            let now = rpc::now();
            let req = p.make(
                None,
                Message {
                    agent: Some(agent),
                    kind: None,
                    runtime: "cli",
                    summary: "synthetic check",
                    body: "sample body",
                },
                now,
            )?;
            let sent = dispatch(p, root, agent, "atlas", json!({"op":"send","event":req}))?;
            if sent["status"] != "pending" {
                return Err("unexpected initial status");
            }
            let retry = dispatch(p, root, agent, "atlas", json!({"op":"send","event":req}))?;
            if retry["duplicate"] != true {
                return Err("retry was not deduplicated");
            }
            let cid = {
                let raw = serde_json::to_value(&req).map_err(|_| "serialization failed")?;
                raw["conversation_id"]
                    .as_str()
                    .ok_or("missing conversation_id")?
                    .to_owned()
            };
            let read = dispatch(
                p,
                root,
                agent,
                "atlas",
                json!({"op":"read","conversation_id":cid}),
            )?;
            if read["status"] != "pending" {
                return Err("unexpected read status");
            }
            if dispatch(p, root, agent, "worker", json!({"op":"peek"}))? != json!(true) {
                return Err("pending request missing");
            }
            let claim = dispatch(p, root, agent, "worker", json!({"op":"claim"}))?;
            let lease = claim["lease"].as_str().ok_or("claim failed")?;
            let last = claim["history"]
                .as_array()
                .and_then(|h| h.last())
                .ok_or("claim missing history")?;
            let last_event = Event::decode(last.to_string().as_bytes())?;
            let reply = p.make(
                Some(&last_event),
                Message {
                    agent: Some(agent),
                    kind: None,
                    runtime: "fixture",
                    summary: "synthetic reply",
                    body: "ok",
                },
                rpc::now(),
            )?;
            dispatch(
                p,
                root,
                agent,
                "worker",
                json!({"op":"reply","event":reply,"lease":lease}),
            )?;
            let after_reply = dispatch(
                p,
                root,
                agent,
                "atlas",
                json!({"op":"read","conversation_id":cid}),
            )?;
            if after_reply["status"] != "response" {
                return Err("reply missing");
            }
            let followup = p.make(
                Some(&reply),
                Message {
                    agent: Some(agent),
                    kind: Some("handover"),
                    runtime: "cli",
                    summary: "resume",
                    body: "continue",
                },
                rpc::now(),
            )?;
            let followup_id = {
                let raw = serde_json::to_value(&followup).map_err(|_| "serialization failed")?;
                raw["task_id"].as_str().ok_or("missing task_id")?.to_owned()
            };
            dispatch(
                p,
                root,
                agent,
                "atlas",
                json!({"op":"send","event":followup}),
            )?;
            let cancelled = dispatch(
                p,
                root,
                agent,
                "atlas",
                json!({"op":"cancel","conversation_id":cid,"task_id":followup_id}),
            )?;
            if cancelled["status"] != "cancelled" {
                return Err("cancel failed");
            }
            if dispatch(p, root, agent, "worker", json!({"op":"peek"}))? != json!(false) {
                return Err("cancelled work still pending");
            }
            let listing = dispatch(p, root, agent, "atlas", json!({"op":"list"}))?;
            if listing
                .as_array()
                .and_then(|rows| rows.first())
                .map(|r| &r["status"])
                != Some(&json!("cancelled"))
            {
                return Err("incorrect listing");
            }
            verified.push(agent.to_owned());
        }
        Ok(verified)
    })
}

fn verify_mcp_stdio(args: &Args) -> Result<(), &'static str> {
    let config = args
        .config
        .as_deref()
        .ok_or("--config is required for --mode mcp-stdio")?;
    let format = match args.format {
        Format::Toml => "toml",
        Format::Json => "json",
    };
    let spec = load_server_config(config, format, &args.server_name)?;
    let mut probe = McpProbe::spawn(&spec, Duration::from_secs(40))?;
    probe.initialize()?;
    let names = probe.list_tools()?;
    check_tools(&names)?;
    println!(
        "Verified MCP stdio server '{}' tools: {}",
        args.server_name,
        names.join(", ")
    );
    Ok(())
}

pub fn execute(args: std::env::ArgsOs) -> ExitCode {
    let args = Args::parse_from(std::iter::once("atlas-bridge verify".into()).chain(args));
    let result = match args.mode {
        Mode::Local => verify_local().map(|agents| {
            for agent in agents {
                println!("{agent}: local lifecycle OK");
            }
        }),
        Mode::McpStdio => verify_mcp_stdio(&args),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}
