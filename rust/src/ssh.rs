//! Restricted OpenSSH transports. Only the worker route supplies a fixed executable path.
use crate::{Protocol, Result, queue::MAX_REQUEST_BYTES, rpc};
use serde_json::{Value, json};
use std::{
    env,
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub enum Route<'a> {
    Alias(Option<&'a str>),
    Gateway,
}

fn valid_target(text: &str, allow_user: bool) -> bool {
    !text.is_empty()
        && !text.starts_with('-')
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b) || (allow_user && b == b'@'))
}

fn openssh() -> Command {
    #[cfg(windows)]
    let cmd = Command::new(
        PathBuf::from(env::var_os("WINDIR").unwrap_or_else(|| "C:/Windows".into()))
            .join("System32/OpenSSH/ssh.exe"),
    );
    #[cfg(not(windows))]
    let cmd = Command::new("ssh");
    cmd
}

fn transient(err: &[u8]) -> bool {
    let text = String::from_utf8_lossy(err).to_ascii_lowercase();
    ![
        "permission denied",
        "host key",
        "host identification",
        "bad configuration",
    ]
    .iter()
    .any(|s| text.contains(s))
        && [
            "timed out",
            "connection reset",
            "connection closed",
            "connection refused",
            "temporary failure in name resolution",
            "broken pipe",
            "no route to host",
        ]
        .iter()
        .any(|s| text.contains(s))
}

fn execute(mut cmd: Command, mut raw: Vec<u8>, timeout: u64) -> Result<Value> {
    raw.push(b'\n');
    if raw.len() > MAX_REQUEST_BYTES {
        return Err("oversized request");
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| "cannot launch OpenSSH")?;
    let mut input = child.stdin.take().ok_or("stdin")?;
    let output = child.stdout.take().ok_or("stdout")?;
    let stderr = child.stderr.take().ok_or("stderr")?;
    let (errors, err_rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.take(16384).read_to_end(&mut buf);
        let _ = errors.send(buf);
    });
    let deadline = Instant::now() + Duration::from_secs(timeout);
    // Allow the parent to enforce a deadline even if either pipe blocks.
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = Vec::new();
        let result = input.write_all(&raw);
        drop(input);
        let read = result.and_then(|_| {
            output
                .take(rpc::MAX_RESPONSE_BYTES as u64 + 1)
                .read_to_end(&mut buf)
        });
        let _ = tx.send(read.map(|_| buf));
    });
    let result = (|| {
        let data = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| "SSH timeout")?
            .map_err(|_| "SSH pipe failure")?;
        if data.len() > rpc::MAX_RESPONSE_BYTES {
            return Err("oversized response");
        }
        loop {
            if let Some(status) = child.try_wait().map_err(|_| "SSH wait failure")? {
                if status.code() == Some(255)
                    && err_rx
                        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        .is_ok_and(|err| transient(&err))
                {
                    return Err("transient SSH failure");
                }
                if !status.success() {
                    return Err("SSH or endpoint rejected request");
                }
                break;
            }
            if Instant::now() >= deadline {
                return Err("SSH timeout");
            }
            thread::sleep(Duration::from_millis(10));
        }
        let mut msg: Value = serde_json::from_slice(&data).map_err(|_| "invalid response")?;
        if msg["ok"] != true {
            return Err("request rejected");
        }
        msg.get_mut("result")
            .map(Value::take)
            .ok_or("missing result")
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

impl Protocol<'_> {
    pub fn ssh(&self, route: Route<'_>, agent: &str, query: Value) -> Result<Value> {
        if !crate::queue::valid_id(agent) || !self.agents.contains(&agent) {
            return Err("unknown agent");
        }
        let mut cmd = openssh();
        let (message, timeout) = match route {
            Route::Alias(prefix) => {
                let prefix = match prefix {
                    Some(s) => s.to_owned(),
                    None => match env::var("ATLAS_SSH_ALIAS_PREFIX") {
                        Ok(prefix) => prefix,
                        Err(env::VarError::NotPresent) => "atlas-".to_owned(),
                        Err(_) => return Err("invalid prefix"),
                    },
                };
                if !valid_target(&prefix, false) {
                    return Err("invalid prefix");
                }
                cmd.args([
                    "-T",
                    "-a",
                    "-x",
                    "-o",
                    "BatchMode=yes",
                    "-o",
                    "StrictHostKeyChecking=yes",
                    "-o",
                    "ClearAllForwardings=yes",
                ])
                .arg(format!("{prefix}{agent}"));
                (query, 20)
            }
            Route::Gateway => {
                let target = rpc::setting("ATLAS_SSH_TARGET", "")?;
                if !valid_target(&target, true) {
                    return Err("invalid SSH target");
                }
                let key = rpc::setting("ATLAS_SSH_KEY", "")?;
                let path = if key.is_empty() || key.starts_with("~/") {
                    let home = env::home_dir().ok_or("missing home directory")?;
                    home.join(
                        key.strip_prefix("~/")
                            .unwrap_or(".ssh/atlas-bridge/id_ed25519"),
                    )
                } else {
                    PathBuf::from(key)
                };
                if !path.is_file() {
                    return Err("missing SSH key");
                }
                cmd.args(["-F", "none", "-T", "-a", "-x", "-i"])
                    .arg(path)
                    .args([
                        "-o",
                        "BatchMode=yes",
                        "-o",
                        "IdentitiesOnly=yes",
                        "-o",
                        "StrictHostKeyChecking=yes",
                        "-o",
                        "UpdateHostKeys=no",
                        "-o",
                        "ClearAllForwardings=yes",
                        "-o",
                        "ConnectTimeout=6",
                    ])
                    .arg(target);
                (json!({"agent":agent,"request":query}), 14)
            }
        };
        execute(
            cmd,
            serde_json::to_vec(&message).map_err(|_| "invalid query")?,
            timeout,
        )
    }
}

/// Worker calls only retry a transient failure for health, peek or renew.
pub fn worker(host: &str, query: Value) -> Result<Value> {
    if host.is_empty()
        || host.starts_with('-')
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._@:".contains(&b))
    {
        return Err("invalid worker host");
    }
    let op = query["op"].as_str().ok_or("missing operation")?;
    let (timeout, retry) = match op {
        "health" | "peek" => (8, true),
        "renew" => (10, true),
        "claim" | "reply" => (12, false),
        _ => return Err("unknown worker operation"),
    };
    let command = match env::var("ATLAS_WORKER_COMMAND") {
        Ok(s) => s.trim().to_owned(),
        Err(env::VarError::NotPresent) => "/usr/local/bin/atlas-worker".to_string(),
        Err(_) => return Err("invalid command"),
    };
    if !command.starts_with('/') || command.chars().any(char::is_whitespace) {
        return Err("invalid command");
    }
    let quoted = if command
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
    {
        command
    } else {
        format!("'{}'", command.replace('\'', "'\\''"))
    };
    let send = || {
        let mut cmd = openssh();
        cmd.args([
            "-T",
            "-a",
            "-x",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ClearAllForwardings=yes",
            "-o",
            "ConnectTimeout=8",
        ]);
        if let Some(config) = env::var_os("ATLAS_WORKER_SSH_CONFIG").filter(|s| !s.is_empty()) {
            let path = PathBuf::from(config);
            if !path.is_absolute() || !path.is_file() {
                return Err("invalid config");
            }
            cmd.arg("-F").arg(path);
        }
        cmd.arg(host).arg(&quoted);
        execute(cmd, query.to_string().into_bytes(), timeout)
    };
    match send() {
        Err("transient SSH failure" | "SSH timeout") if retry => {
            thread::sleep(Duration::from_millis(800));
            send()
        }
        result => result,
    }
}
