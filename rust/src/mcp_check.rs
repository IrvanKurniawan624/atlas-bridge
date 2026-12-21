//! Bounded MCP stdio probe client and config helpers for `verify` and `connect`.
use crate::Result;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

pub const EXPECTED_TOOLS: [&str; 10] = [
    "atlas_context",
    "list_agents",
    "new_request_id",
    "send_request",
    "handover",
    "list_conversations",
    "read_conversation",
    "check_status",
    "wait_for_response",
    "cancel_task",
];

const MAX_RESPONSE_LINE_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerSpec {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// Launch the current installation, never an unrelated command on PATH.
pub fn controller_command(python: Option<&str>) -> Result<String> {
    if let Some(path) = python {
        return Ok(path.to_owned());
    }
    let mut path = std::env::current_exe().map_err(|_| "cannot locate installed executable")?;
    // Windows hard links can retain the old launcher name.
    if matches!(
        path.file_stem().and_then(|s| s.to_str()),
        Some("atlas-bridge-connect" | "atlas-bridge-register")
    ) {
        path.set_file_name(format!("atlas-bridge{}", std::env::consts::EXE_SUFFIX));
        if !path.is_file() {
            return Err("install atlas-bridge beside the compatibility link");
        }
    }
    path.into_os_string()
        .into_string()
        .map_err(|_| "MCP path requires UTF-8")
}

pub fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

pub fn check_tools(names: &[String]) -> Result<()> {
    let expected: BTreeSet<&str> = EXPECTED_TOOLS.into_iter().collect();
    let actual: BTreeSet<&str> = names.iter().map(String::as_str).collect();
    if names.len() != expected.len() || actual != expected {
        return Err("MCP tool names do not match the Atlas Bridge interface");
    }
    Ok(())
}

pub fn validate_server_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && bytes[0].is_ascii_alphanumeric()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
}

pub fn validate_ssh_target(target: &str) -> bool {
    let bytes = target.as_bytes();
    !bytes.is_empty()
        && (bytes[0].is_ascii_alphanumeric() || bytes[0] == b'_')
        && bytes[1..].iter().all(|b| {
            b.is_ascii_alphanumeric() || *b == b'_' || *b == b'.' || *b == b'@' || *b == b'-'
        })
}

pub fn load_server_config(path: &Path, format: &str, server_name: &str) -> Result<ServerSpec> {
    let raw = fs::read_to_string(path).map_err(|_| "failed to read MCP config")?;
    let clean = strip_bom(&raw);
    match format {
        "toml" => {
            let doc: toml::Value = toml::from_str(clean).map_err(|_| "invalid TOML config")?;
            let entry = doc
                .get("mcp_servers")
                .and_then(toml::Value::as_table)
                .and_then(|t| t.get(server_name))
                .and_then(toml::Value::as_table)
                .ok_or("MCP server entry not found")?;
            let command = entry
                .get("command")
                .and_then(toml::Value::as_str)
                .ok_or("missing server command")?
                .to_owned();
            let args = match entry.get("args") {
                None => Vec::new(),
                Some(val) => val
                    .as_array()
                    .ok_or("invalid server args")?
                    .iter()
                    .map(|item| item.as_str().map(str::to_owned).ok_or("invalid server arg"))
                    .collect::<Result<Vec<_>>>()?,
            };
            let mut env = BTreeMap::new();
            if let Some(table) = entry.get("env") {
                let map = table.as_table().ok_or("invalid server env")?;
                for (k, v) in map {
                    let s = v.as_str().ok_or("invalid server env value")?;
                    env.insert(k.clone(), s.to_owned());
                }
            }
            Ok(ServerSpec { command, args, env })
        }
        "json" => {
            let doc: Value = serde_json::from_str(clean).map_err(|_| "invalid JSON config")?;
            let entry = doc
                .get("mcpServers")
                .and_then(Value::as_object)
                .and_then(|t| t.get(server_name))
                .and_then(Value::as_object)
                .ok_or("MCP server entry not found")?;
            let command = entry
                .get("command")
                .and_then(Value::as_str)
                .ok_or("missing server command")?
                .to_owned();
            let args = match entry.get("args") {
                None => Vec::new(),
                Some(val) => val
                    .as_array()
                    .ok_or("invalid server args")?
                    .iter()
                    .map(|item| item.as_str().map(str::to_owned).ok_or("invalid server arg"))
                    .collect::<Result<Vec<_>>>()?,
            };
            let mut env = BTreeMap::new();
            if let Some(obj) = entry.get("env") {
                let map = obj.as_object().ok_or("invalid server env")?;
                for (k, v) in map {
                    let s = v.as_str().ok_or("invalid server env value")?;
                    env.insert(k.clone(), s.to_owned());
                }
            }
            Ok(ServerSpec { command, args, env })
        }
        _ => Err("unsupported config format"),
    }
}

pub struct McpProbe {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<Result<Value>>,
    next_id: u64,
    deadline: Instant,
}

impl McpProbe {
    pub fn spawn(spec: &ServerSpec, timeout: Duration) -> Result<Self> {
        let mut cmd = Command::new(&spec.command);
        cmd.args(&spec.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if !spec.env.is_empty() {
            cmd.envs(&spec.env);
        }
        let mut child = cmd.spawn().map_err(|_| "failed to start MCP server")?;
        let stdin = child.stdin.take().ok_or("MCP stdin unavailable")?;
        let stdout = child.stdout.take().ok_or("MCP stdout unavailable")?;
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut buf = Vec::new();
                let read = reader
                    .by_ref()
                    .take(MAX_RESPONSE_LINE_BYTES as u64 + 1)
                    .read_until(b'\n', &mut buf);
                match read {
                    Ok(0) => break,
                    Ok(_) if buf.len() > MAX_RESPONSE_LINE_BYTES => {
                        let _ = tx.send(Err("MCP response exceeded size limit"));
                        break;
                    }
                    Ok(_) => {
                        let trimmed = buf.trim_ascii();
                        if trimmed.is_empty() {
                            continue;
                        }
                        let parsed = serde_json::from_slice::<Value>(trimmed)
                            .map_err(|_| "invalid MCP JSON-RPC response");
                        let stop = parsed.is_err();
                        if tx.send(parsed).is_err() || stop {
                            break;
                        }
                    }
                    Err(_) => {
                        let _ = tx.send(Err("MCP stdout read failed"));
                        break;
                    }
                }
            }
        });
        Ok(Self {
            child,
            stdin: Some(stdin),
            rx,
            next_id: 1,
            deadline: Instant::now() + timeout,
        })
    }

    fn send(&mut self, message: &Value) -> Result<()> {
        let stdin = self.stdin.as_mut().ok_or("MCP stdin closed")?;
        let mut bytes = serde_json::to_vec(message).map_err(|_| "invalid MCP request")?;
        bytes.push(b'\n');
        stdin.write_all(&bytes).map_err(|_| "MCP write failed")?;
        stdin.flush().map_err(|_| "MCP flush failed")?;
        Ok(())
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        self.send(&payload)?;
        loop {
            let remaining = self
                .deadline
                .checked_duration_since(Instant::now())
                .ok_or("MCP probe timed out")?;
            let msg = match self.rx.recv_timeout(remaining) {
                Ok(result) => result?,
                Err(RecvTimeoutError::Timeout) => return Err("MCP probe timed out"),
                Err(RecvTimeoutError::Disconnected) => return Err("MCP server exited early"),
            };
            if msg.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if msg.get("error").is_some() {
                return Err("MCP RPC error");
            }
            return msg.get("result").cloned().ok_or("missing MCP result");
        }
    }

    pub fn initialize(&mut self) -> Result<()> {
        let _ = self.request(
            "initialize",
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {
                    "name": "atlas-bridge-check",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
        )?;
        self.send(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
        }))
    }

    pub fn list_tools(&mut self) -> Result<Vec<String>> {
        let result = self.request("tools/list", json!({}))?;
        let tools = result
            .get("tools")
            .and_then(Value::as_array)
            .ok_or("invalid tools/list response")?;
        tools
            .iter()
            .map(|tool| {
                tool.get("name")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or("invalid tool entry")
            })
            .collect()
    }

    pub fn call_tool(&mut self, name: &str, arguments: Value) -> Result<String> {
        let result = self.request(
            "tools/call",
            json!({
                "name": name,
                "arguments": arguments,
            }),
        )?;
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            return Err("MCP tool call returned an error");
        }
        result
            .get("content")
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .and_then(|item| item.get("text"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or("MCP tool response missing text content")
    }
}

impl Drop for McpProbe {
    fn drop(&mut self) {
        self.stdin.take();
        let wait_until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < wait_until {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            thread::sleep(Duration::from_millis(25));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
