//! Preview or register a stdio server using each assistant's own MCP CLI.

use atlas_bridge_core::{
    mcp_check::{McpProbe, ServerSpec, check_tools, validate_server_name, validate_ssh_target},
    queue::valid_id,
    rpc,
};
use clap::{Parser, ValueEnum};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    thread,
    time::Duration,
};

#[derive(Copy, Clone, PartialEq, Eq, ValueEnum)]
enum ClientChoice {
    Codex,
    Claude,
    Agy,
    Both,
    All,
    Doctor,
}

#[derive(Parser)]
struct Args {
    /// Assistant CLI to target, or `doctor` for a local check.
    #[arg(value_enum)]
    client: ClientChoice,
    /// Server name (default atlas-demo or atlas-core).
    #[arg(long)]
    name: Option<String>,
    /// Opt into an enrolled SSH bridge, e.g. user@host.
    #[arg(long)]
    target: Option<String>,
    /// Existing SSH key file path.
    #[arg(long)]
    identity: Option<PathBuf>,
    /// Comma-separated worker account names.
    #[arg(long)]
    agents: Option<String>,
    /// Controller identity on the SSH bridge.
    #[arg(long)]
    controller: Option<String>,
    /// Optional legacy Python executable to invoke `-I -m atlas_bridge.atlas_mcp`.
    #[arg(long)]
    python: Option<String>,
    /// Register using the native CLI after local checks.
    #[arg(long)]
    apply: bool,
}

struct Server {
    client: &'static str,
    name: String,
    env: BTreeMap<String, String>,
    demo: bool,
    legacy: bool,
}

impl Server {
    fn args(&self) -> Vec<String> {
        let mut out = if self.legacy {
            vec![
                "-I".to_owned(),
                "-m".to_owned(),
                "atlas_bridge.atlas_mcp".to_owned(),
            ]
        } else {
            vec!["mcp".to_owned()]
        };
        if self.demo {
            out.push("--demo".to_owned());
        }
        out
    }

    fn command_args(&self, command: &str) -> Vec<String> {
        let mut cmd = vec!["mcp".to_owned(), "add".to_owned()];
        if self.client == "agy" {
            // `agy mcp add` requires all flags before `<name>`.
            cmd.extend(["--type".to_owned(), "stdio".to_owned()]);
            for (key, value) in &self.env {
                cmd.push("--env".to_owned());
                cmd.push(format!("{key}={value}"));
            }
            cmd.push(self.name.clone());
            cmd.push("--".to_owned());
            cmd.push(command.to_owned());
            cmd.extend(self.args());
            return cmd;
        }
        if self.client == "claude" {
            cmd.extend([
                "--scope".to_owned(),
                "local".to_owned(),
                "--transport".to_owned(),
                "stdio".to_owned(),
            ]);
        }
        cmd.push(self.name.clone());
        for (key, value) in &self.env {
            cmd.push("--env".to_owned());
            cmd.push(format!("{key}={value}"));
        }
        cmd.push("--".to_owned());
        cmd.push(command.to_owned());
        cmd.extend(self.args());
        cmd
    }

    fn removal(&self) -> String {
        let scope = if self.client == "claude" {
            "--scope local "
        } else {
            ""
        };
        format!("{} mcp remove {scope}{}", self.client, self.name)
    }
}

fn find_executable(name: &str) -> Option<PathBuf> {
    let target = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(&target);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn absolutize_identity(path: &Path) -> Result<String, &'static str> {
    let expanded = if let Some(raw) = path.to_str() {
        rpc::expand(raw)?
    } else {
        path.to_path_buf()
    };
    let absolute = if expanded.is_absolute() {
        expanded
    } else {
        env::current_dir()
            .map_err(|_| "working directory unavailable")?
            .join(expanded)
    };
    if !absolute.is_file() {
        return Err("The SSH identity path must point to an existing file.");
    }
    let text = absolute
        .to_str()
        .ok_or("The SSH identity path must be valid UTF-8.")?;
    if text.contains('\n') || text.contains('\r') {
        return Err("The SSH identity path must point to an existing file.");
    }
    Ok(text.to_owned())
}

fn plan(args: &Args) -> Result<Vec<Server>, &'static str> {
    let demo = args.target.is_none();
    if demo && (args.identity.is_some() || args.agents.is_some() || args.controller.is_some()) {
        return Err("Provide --target, --identity and --agents together for SSH.");
    }
    let mut env_map = BTreeMap::new();
    env_map.insert("ATLAS_AGENT_ID".to_owned(), "atlas-client".to_owned());
    env_map.insert("ATLAS_AGENTS".to_owned(), "alpha,beta".to_owned());
    if !demo {
        let target = args.target.as_deref().unwrap_or_default();
        let (Some(identity), Some(agents_raw)) = (args.identity.as_deref(), args.agents.as_deref())
        else {
            return Err("SSH requires --target, --identity and --agents.");
        };
        if !validate_ssh_target(target) {
            return Err("Invalid SSH target.");
        }
        let key = absolutize_identity(identity)?;
        let controller = args.controller.as_deref().unwrap_or("atlas-client");
        if !valid_id(controller) {
            return Err("invalid agent ID");
        }
        let mut agents = Vec::new();
        let mut seen = BTreeSet::new();
        for part in agents_raw.split(',') {
            let trimmed = part.trim();
            if !valid_id(trimmed) {
                return Err("invalid agent ID");
            }
            if !seen.insert(trimmed.to_owned()) || trimmed == controller {
                return Err("Use distinct worker and controller IDs.");
            }
            agents.push(trimmed.to_owned());
        }
        env_map.insert("ATLAS_AGENT_ID".to_owned(), controller.to_owned());
        env_map.insert("ATLAS_AGENTS".to_owned(), agents.join(","));
        env_map.insert("ATLAS_SSH_KEY".to_owned(), key);
        env_map.insert("ATLAS_SSH_TARGET".to_owned(), target.to_owned());
    }
    let default_name = if demo { "atlas-demo" } else { "atlas-core" };
    let name = args.name.as_deref().unwrap_or(default_name);
    if !validate_server_name(name) {
        return Err("Use a server name of up to 64 letters, digits, hyphens or underscores.");
    }
    let clients: &[&'static str] = match args.client {
        ClientChoice::All => &["codex", "claude", "agy"],
        ClientChoice::Both => &["codex", "claude"],
        ClientChoice::Codex | ClientChoice::Doctor => &["codex"],
        ClientChoice::Claude => &["claude"],
        ClientChoice::Agy => &["agy"],
    };
    Ok(clients
        .iter()
        .map(|&client| {
            let mut server_env = env_map.clone();
            let runtime = match client {
                "codex" => "codex",
                "claude" => "claude-code",
                "agy" => "antigravity",
                _ => client,
            };
            server_env.insert("ATLAS_RUNTIME".to_owned(), runtime.to_owned());
            Server {
                client,
                name: name.to_owned(),
                env: server_env,
                demo,
                legacy: args.python.is_some(),
            }
        })
        .collect())
}

struct CmdOutput {
    status: Option<i32>,
    stdout: String,
    stderr: String,
}

fn native_run(path: &Path, args: &[String]) -> Result<CmdOutput, &'static str> {
    let mut child = Command::new(path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| "failed to invoke assistant CLI")?;
    let mut stdout_handle = child.stdout.take();
    let mut stderr_handle = child.stderr.take();
    let out_thread = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut r) = stdout_handle {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    });
    let err_thread = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut r) = stderr_handle {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    });
    let wait_result = {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if std::time::Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(25));
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err("assistant CLI timed out");
                }
                Err(_) => break Err("failed waiting for assistant CLI"),
            }
        }
    };
    let status = wait_result?;
    let stdout = String::from_utf8_lossy(&out_thread.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&err_thread.join().unwrap_or_default()).into_owned();
    Ok(CmdOutput {
        status: status.code(),
        stdout,
        stderr,
    })
}

fn check_server(server: &Server, command: &str) -> Result<(), &'static str> {
    let spec = ServerSpec {
        command: command.to_owned(),
        args: server.args(),
        env: server.env.clone(),
    };
    let mut probe = McpProbe::spawn(&spec, Duration::from_secs(40))?;
    probe.initialize()?;
    let tools = probe.list_tools()?;
    check_tools(&tools)?;
    let agents: Vec<&str> = server
        .env
        .get("ATLAS_AGENTS")
        .map(String::as_str)
        .unwrap_or_default()
        .split(',')
        .collect();
    let routes_text = probe.call_tool("list_agents", json!({"probe": false}))?;
    let routes: Value =
        serde_json::from_str(&routes_text).map_err(|_| "Unexpected controller routes.")?;
    let route_keys: Vec<&str> = routes
        .as_object()
        .ok_or("Unexpected controller routes.")?
        .keys()
        .map(String::as_str)
        .collect();
    if route_keys != agents {
        // Order-sensitive check matching Python dict ordering if preserve_order is enabled.
        let mut expected_sorted = agents.clone();
        expected_sorted.sort_unstable();
        let mut actual_sorted = route_keys;
        actual_sorted.sort_unstable();
        if actual_sorted != expected_sorted {
            return Err("Unexpected controller routes.");
        }
    }
    if server.demo {
        let uid = probe.call_tool("new_request_id", json!({}))?;
        let req_text = probe.call_tool(
            "send_request",
            json!({"agent": agents[0], "summary": "Demo", "body": "ping", "request_id": uid}),
        )?;
        let req: Value =
            serde_json::from_str(&req_text).map_err(|_| "Unexpected local echo response.")?;
        let cid = req["conversation_id"]
            .as_str()
            .ok_or("Unexpected local echo response.")?;
        let row_text = probe.call_tool(
            "read_conversation",
            json!({"agent": agents[0], "conversation_id": cid}),
        )?;
        let row: Value =
            serde_json::from_str(&row_text).map_err(|_| "Unexpected local echo response.")?;
        let history = row["history"]
            .as_array()
            .ok_or("Unexpected local echo response.")?;
        let expected_runtime = server
            .env
            .get("ATLAS_RUNTIME")
            .map(String::as_str)
            .unwrap_or_default();
        if row["status"] != "response"
            || history.last().and_then(|e| e["body"].as_str()) != Some("ping")
            || history.first().and_then(|e| e["runtime"].as_str()) != Some(expected_runtime)
        {
            return Err("Unexpected local echo response.");
        }
    }
    println!(
        "10 tools verified. {}",
        if server.demo {
            "Local echo passed."
        } else {
            "Routes verified locally. SSH was not contacted."
        }
    );
    Ok(())
}

fn register(server: &Server, cli_path: &Path, command: &str) -> Result<(), &'static str> {
    if server.client == "codex" {
        let get_args = vec![
            "mcp".to_owned(),
            "get".to_owned(),
            server.name.clone(),
            "--json".to_owned(),
        ];
        let result = native_run(cli_path, &get_args)?;
        if result.status == Some(0) {
            let previous: Value = serde_json::from_str(&result.stdout)
                .map_err(|_| "Could not verify Codex registration. Check codex mcp list.")?;
            let transport = &previous["transport"];
            let args_match = transport["args"].as_array().is_some_and(|arr| {
                let expected = server.args();
                arr.len() == expected.len()
                    && arr
                        .iter()
                        .zip(expected.iter())
                        .all(|(a, b)| a.as_str() == Some(b.as_str()))
            });
            let env_match = transport["env"].as_object().is_some_and(|obj| {
                obj.len() == server.env.len()
                    && server
                        .env
                        .iter()
                        .all(|(k, v)| obj.get(k).and_then(Value::as_str) == Some(v.as_str()))
            });
            if previous["enabled"] == true
                && transport["type"] == "stdio"
                && transport["command"] == command
                && args_match
                && env_match
            {
                println!("Codex already has matching {}. No changes.", server.name);
                return Ok(());
            }
            eprintln!(
                "error: Codex already has {}. Choose another --name.",
                server.name
            );
            return Err("duplicate Codex MCP server");
        }
        let missing_msg = format!("No MCP server named '{}' found.", server.name);
        if result.status != Some(1) || !result.stderr.contains(&missing_msg) {
            return Err("Could not verify Codex registration. Check codex mcp list.");
        }
    }
    if server.client == "agy" {
        // `agy mcp add` can overwrite an existing server; check `agy mcp list` first.
        let list_args = vec!["mcp".to_owned(), "list".to_owned()];
        let result = native_run(cli_path, &list_args)?;
        if result.status != Some(0) {
            return Err("Could not verify Antigravity registration. Check agy mcp list.");
        }
        let exists = result.stdout.lines().any(|line| {
            line.split_whitespace()
                .next()
                .is_some_and(|token| token.trim_end_matches(':') == server.name)
        });
        if exists {
            eprintln!(
                "error: Antigravity already has {}. Remove it first or choose another --name.",
                server.name
            );
            return Err("duplicate Antigravity MCP server");
        }
    }
    let add_args = server.command_args(command);
    let result = native_run(cli_path, &add_args)?;
    if result.status != Some(0) {
        return Err("assistant CLI did not add server; check duplicates and permissions");
    }
    println!(
        "Added {} to {}. To remove: {}",
        server.name,
        server.client,
        server.removal()
    );
    Ok(())
}

fn run(args: &Args) -> Result<(), &'static str> {
    let command = atlas_bridge_core::mcp_check::controller_command(args.python.as_deref())?;
    if args.client == ClientChoice::Doctor {
        if args.name.is_some()
            || args.target.is_some()
            || args.identity.is_some()
            || args.agents.is_some()
            || args.controller.is_some()
            || args.apply
        {
            return Err("doctor takes no connection options");
        }
        for client in ["codex", "claude", "agy"] {
            let status = if find_executable(client).is_some() {
                "available"
            } else {
                "CLI not found"
            };
            println!("{client}: {status}");
        }
        let server = &plan(args)?[0];
        return check_server(server, &command);
    }

    let servers = plan(args)?;
    let paths: BTreeMap<&'static str, Option<PathBuf>> = servers
        .iter()
        .map(|s| (s.client, find_executable(s.client)))
        .collect();
    let cwd = env::current_dir().map_err(|_| "working directory unavailable")?;
    for server in &servers {
        let scope = match server.client {
            "codex" => "Codex user profile".to_owned(),
            "agy" => "Antigravity user profile".to_owned(),
            _ => format!("Claude Code local project {}", cwd.display()),
        };
        let mode = if server.demo {
            "offline demo".to_owned()
        } else {
            format!("SSH {}", args.target.as_deref().unwrap_or_default())
        };
        println!(
            "{scope} | {} | {mode} | {}",
            server.name,
            server
                .env
                .get("ATLAS_AGENTS")
                .map(String::as_str)
                .unwrap_or_default()
        );
        check_server(server, &command)?;
    }
    let missing: Vec<&str> = paths
        .iter()
        .filter_map(|(&client, path)| if path.is_none() { Some(client) } else { None })
        .collect();
    if !missing.is_empty() {
        println!("CLI missing from PATH: {}", missing.join(", "));
    }
    if !args.apply {
        println!("Preview only. Run again with --apply to register.");
        return Ok(());
    }
    if !missing.is_empty() {
        return Err("Install the missing CLI before applying.");
    }
    for server in &servers {
        let cli_path = paths
            .get(server.client)
            .and_then(Option::as_deref)
            .ok_or("missing CLI")?;
        register(server, cli_path, &command)?;
    }
    Ok(())
}

pub fn execute(args: std::env::ArgsOs) -> ExitCode {
    let args = Args::parse_from(std::iter::once("atlas-bridge connect".into()).chain(args));
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agy_command_places_flags_before_name() {
        let mut env = BTreeMap::new();
        env.insert("ATLAS_RUNTIME".to_owned(), "antigravity".to_owned());
        let server = Server {
            client: "agy",
            name: "atlas-demo".to_owned(),
            env,
            demo: true,
            legacy: false,
        };
        let cmd = server.command_args("atlas-bridge");
        let name_idx = cmd.iter().position(|t| t == "atlas-demo").unwrap();
        let type_idx = cmd.iter().position(|t| t == "--type").unwrap();
        let env_idx = cmd.iter().position(|t| t == "--env").unwrap();
        assert!(type_idx < name_idx);
        assert!(env_idx < name_idx);
        assert_eq!(
            &cmd[name_idx + 1..],
            &["--", "atlas-bridge", "mcp", "--demo"]
        );
        assert_eq!(server.removal(), "agy mcp remove atlas-demo");
    }
}
