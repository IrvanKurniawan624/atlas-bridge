#![forbid(unsafe_code)]
mod commands;

use std::{
    env,
    path::Path,
    process::{ExitCode, Termination},
};

const HELP: &str = "Atlas Bridge - exchange tasks between assistants

Usage: atlas-bridge <command> [arguments]

  connect        Check setup (doctor) or register an assistant
  peer           Exchange local messages or serve a peer over MCP
  mcp            Start the controller MCP server on stdio
  register       Preview or update a client configuration file
  verify         Check local queues or a configured MCP server
  client         Prepare or exchange events over SSH
  adapter        Run the worker adapter
  gateway        Serve the restricted SSH gateway
  endpoint       Serve a fixed agent and role with --queue-dir
  workers        Serve a systemd-activated socket (Linux)
  worker-client  Send a local worker request (Linux)

Start with: atlas-bridge connect doctor";

fn main() -> ExitCode {
    let mut args = env::args_os();
    let program = args.next().unwrap_or_default();
    // Old launcher links select a fixed command without consuming any arguments.
    let alias = Path::new(&program)
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| match s {
            "atlas-worker" => Some("worker-client"),
            _ => s.strip_prefix("atlas-bridge-"),
        })
        .filter(|s| {
            matches!(
                *s,
                "adapter"
                    | "client"
                    | "connect"
                    | "endpoint"
                    | "gateway"
                    | "mcp"
                    | "peer"
                    | "register"
                    | "verify"
                    | "worker-client"
                    | "workers"
            )
        });
    let command = alias.map(Into::into).or_else(|| args.next());
    match command.as_ref().and_then(|s| s.to_str()) {
        Some("-h" | "--help" | "help") => {
            println!("{HELP}");
            ExitCode::SUCCESS
        }
        Some("-V" | "--version") => {
            println!("atlas-bridge {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("adapter") => commands::adapter::execute(args),
        Some("client") => commands::client::execute(args),
        Some("connect") => commands::connect::execute(args),
        Some("endpoint") => commands::endpoint::execute(args),
        Some("gateway") => commands::gateway::execute(args),
        Some("mcp") => commands::mcp::execute(args).report(),
        Some("peer") => commands::peer::execute(args),
        Some("register") => commands::register::execute(args),
        Some("verify") => commands::verify::execute(args),
        Some("worker-client") => commands::worker_client::execute(args),
        Some("workers") => commands::workers::execute(args),
        _ => {
            eprintln!("{HELP}");
            ExitCode::from(2)
        }
    }
}
