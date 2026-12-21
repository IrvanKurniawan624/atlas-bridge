use serde_json::{Value, json};
use std::fs;
use std::process::Command;

#[test]
fn verify_local_passes() {
    let output = Command::new(env!("CARGO_BIN_EXE_atlas-bridge"))
        .arg("verify")
        .args(["--mode", "local"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("alpha: local lifecycle OK"));
    assert!(stdout.contains("delta: local lifecycle OK"));
}

#[test]
fn verify_mcp_stdio_checks_rust_demo_server() {
    let dir = tempfile::Builder::new()
        .prefix("atlas-verify-mcp-")
        .tempdir()
        .unwrap();
    let config_path = dir.path().join("mcp.json");
    let config = json!({
        "mcpServers": {
            "atlas": {
                "command": env!("CARGO_BIN_EXE_atlas-bridge"),
                "args": ["mcp", "--demo"],
                "env": {
                    "ATLAS_AGENT_ID": "atlas-client",
                    "ATLAS_AGENTS": "alpha,beta"
                }
            }
        }
    });
    fs::write(&config_path, serde_json::to_string_pretty(&config).unwrap()).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_atlas-bridge"))
        .arg("verify")
        .args([
            "--mode",
            "mcp-stdio",
            "--format",
            "json",
            "--config",
            config_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("Verified MCP stdio server 'atlas'"));
}

#[test]
fn register_dry_run_apply_backup_and_idempotency() {
    let dir = tempfile::Builder::new()
        .prefix("atlas-register-")
        .tempdir()
        .unwrap();

    // JSON with UTF-8 BOM.
    let json_path = dir.path().join("mcp.json");
    fs::write(
        &json_path,
        "\u{feff}{\"mcpServers\": {\"other\": {\"command\": \"x\"}}}\n",
    )
    .unwrap();

    let dry = Command::new(env!("CARGO_BIN_EXE_atlas-bridge"))
        .arg("register")
        .args([
            "--format",
            "json",
            "--config",
            json_path.to_str().unwrap(),
            "--runtime",
            "claude-code",
            "--env",
            "ATLAS_AGENTS=alpha,beta",
        ])
        .output()
        .unwrap();
    assert!(dry.status.success());
    assert!(String::from_utf8_lossy(&dry.stdout).contains("would update:"));
    assert!(!json_path.with_extension("json.bak").exists());

    let apply = Command::new(env!("CARGO_BIN_EXE_atlas-bridge"))
        .arg("register")
        .args([
            "--format",
            "json",
            "--config",
            json_path.to_str().unwrap(),
            "--runtime",
            "claude-code",
            "--env",
            "ATLAS_AGENTS=alpha,beta",
            "--apply",
        ])
        .output()
        .unwrap();
    assert!(apply.status.success());
    assert!(json_path.with_extension("json.bak").exists());
    let saved: Value = serde_json::from_str(&fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(
        saved["mcpServers"]["atlas"]["env"]["ATLAS_RUNTIME"],
        "claude-code"
    );
    assert_eq!(
        saved["mcpServers"]["atlas"]["env"]["ATLAS_AGENTS"],
        "alpha,beta"
    );
    assert_eq!(
        saved["mcpServers"]["atlas"]["command"],
        env!("CARGO_BIN_EXE_atlas-bridge")
    );
    assert_eq!(
        saved["mcpServers"]["atlas"]["args"],
        serde_json::json!(["mcp"])
    );
    assert_eq!(saved["mcpServers"]["other"]["command"], "x");

    let second = Command::new(env!("CARGO_BIN_EXE_atlas-bridge"))
        .arg("register")
        .args([
            "--format",
            "json",
            "--config",
            json_path.to_str().unwrap(),
            "--apply",
        ])
        .output()
        .unwrap();
    assert!(second.status.success());
    assert!(String::from_utf8_lossy(&second.stdout).contains("unchanged:"));

    // TOML config round-trip.
    let toml_path = dir.path().join("config.toml");
    let toml_apply = Command::new(env!("CARGO_BIN_EXE_atlas-bridge"))
        .arg("register")
        .args([
            "--format",
            "toml",
            "--config",
            toml_path.to_str().unwrap(),
            "--server-name",
            "atlas-test",
            "--python",
            "python3",
            "--runtime",
            "codex",
            "--env",
            "ATLAS_AGENTS=alpha",
            "--apply",
        ])
        .output()
        .unwrap();
    assert!(toml_apply.status.success());
    let raw = fs::read_to_string(&toml_path).unwrap();
    assert!(raw.contains("[mcp_servers.atlas-test]"));
    assert!(raw.contains("startup_timeout_sec = 30"));
    assert!(raw.contains("tool_timeout_sec = 90"));
    assert!(raw.contains("ATLAS_RUNTIME = \"codex\""));
    let parsed: toml::Value = toml::from_str(&raw).unwrap();
    assert!(parsed["mcp_servers"]["atlas-test"].is_table());
}

#[test]
fn connect_validation_errors() {
    let bad_combo = Command::new(env!("CARGO_BIN_EXE_atlas-bridge"))
        .arg("connect")
        .args(["codex", "--agents", "alpha"])
        .output()
        .unwrap();
    assert!(!bad_combo.status.success());

    let missing_ssh = Command::new(env!("CARGO_BIN_EXE_atlas-bridge"))
        .arg("connect")
        .args(["codex", "--target", "user@example.invalid"])
        .output()
        .unwrap();
    assert!(!missing_ssh.status.success());

    let doctor_extra = Command::new(env!("CARGO_BIN_EXE_atlas-bridge"))
        .arg("connect")
        .args(["doctor", "--name", "custom"])
        .output()
        .unwrap();
    assert!(!doctor_extra.status.success());

    let bad_name = Command::new(env!("CARGO_BIN_EXE_atlas-bridge"))
        .arg("connect")
        .args(["claude", "--name", "bad name!"])
        .output()
        .unwrap();
    assert!(!bad_name.status.success());
}

#[test]
fn native_connect_checks_all_clients_without_python() {
    let output = Command::new(env!("CARGO_BIN_EXE_atlas-bridge"))
        .arg("connect")
        .arg("all")
        .env("PATH", "")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.matches("Local echo passed.").count(), 3);
    assert!(stdout.contains("Preview only"));
}
