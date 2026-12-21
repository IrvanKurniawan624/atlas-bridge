//! Explicit, dry-run-by-default MCP client registration helper.
//!
//! Never modifies user configuration unless `--apply` is explicitly passed.
//! Creates a `.bak` backup before writing any existing file.

use atlas_bridge_core::mcp_check::strip_bom;
use clap::{Parser, ValueEnum};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Copy, Clone, ValueEnum)]
enum Format {
    Toml,
    Json,
}

#[derive(Parser)]
struct Args {
    /// Config format.
    #[arg(long, value_enum)]
    format: Format,
    /// Target configuration file path.
    #[arg(long)]
    config: PathBuf,
    /// MCP server key name (default: atlas).
    #[arg(long, default_value = "atlas")]
    server_name: String,
    /// Optional legacy Python executable to invoke `-m atlas_bridge.atlas_mcp`.
    #[arg(long)]
    python: Option<String>,
    /// Value for ATLAS_RUNTIME.
    #[arg(long, default_value = "cli")]
    runtime: String,
    /// Additional non-secret environment variable (repeatable).
    #[arg(long = "env", value_name = "KEY=VALUE")]
    env_pairs: Vec<String>,
    /// Write the updated configuration (creates a .bak backup). Omit for dry-run.
    #[arg(long)]
    apply: bool,
}

fn parse_env(pairs: &[String]) -> Result<BTreeMap<String, String>, &'static str> {
    let mut env = BTreeMap::new();
    for pair in pairs {
        let Some((key, value)) = pair.split_once('=') else {
            return Err("expected KEY=VALUE for --env");
        };
        let key = key.trim();
        if key.is_empty() {
            return Err("environment variable name cannot be empty");
        }
        env.insert(key.to_owned(), value.to_owned());
    }
    Ok(env)
}

fn quote_json(value: &str) -> Result<String, &'static str> {
    serde_json::to_string(value).map_err(|_| "invalid string value")
}

fn render_toml_block(
    server_name: &str,
    command: &str,
    command_args: &[&str],
    runtime: &str,
    extra_env: &BTreeMap<String, String>,
) -> Result<String, &'static str> {
    let mut lines = vec![
        String::new(),
        format!("[mcp_servers.{server_name}]"),
        format!("command = {}", quote_json(command)?),
        format!("args = {}", json!(command_args)),
        "startup_timeout_sec = 30".to_owned(),
        "tool_timeout_sec = 90".to_owned(),
        String::new(),
        format!("[mcp_servers.{server_name}.env]"),
        format!("ATLAS_RUNTIME = {}", quote_json(runtime)?),
    ];
    for (key, value) in extra_env {
        lines.push(format!("{key} = {}", quote_json(value)?));
    }
    Ok(format!("{}\n", lines.join("\n")))
}

fn build_json_entry(
    command: &str,
    command_args: &[&str],
    runtime: &str,
    extra_env: &BTreeMap<String, String>,
) -> Value {
    let mut env = Map::new();
    env.insert("ATLAS_RUNTIME".to_owned(), json!(runtime));
    for (key, value) in extra_env {
        env.insert(key.clone(), json!(value));
    }
    json!({
        "command": command,
        "args": command_args,
        "env": env,
    })
}

fn backup_and_write(path: &Path, existing: &str, updated: &str) -> Result<(), &'static str> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|_| "failed to create config directory")?;
    }
    if path.exists() {
        let current = fs::read_to_string(path).map_err(|_| "failed to re-read config")?;
        if strip_bom(&current) != existing {
            return Err("config changed concurrently");
        }
        let mut bak = path.as_os_str().to_owned();
        bak.push(".bak");
        fs::copy(path, PathBuf::from(bak)).map_err(|_| "failed to create backup")?;
    }
    fs::write(path, updated).map_err(|_| "failed to write config")
}

fn read_existing(path: &Path) -> Result<String, &'static str> {
    if !path.exists() {
        return Ok(String::new());
    }
    let raw = fs::read_to_string(path).map_err(|_| "failed to read config")?;
    Ok(strip_bom(&raw).to_owned())
}

fn update_toml(
    path: &Path,
    server_name: &str,
    block: &str,
    apply: bool,
) -> Result<bool, &'static str> {
    let existing = read_existing(path)?;
    if !existing.trim().is_empty() {
        let parsed: toml::Value = toml::from_str(&existing).map_err(|_| "invalid TOML config")?;
        if parsed
            .get("mcp_servers")
            .and_then(toml::Value::as_table)
            .is_some_and(|t| t.contains_key(server_name))
        {
            return Ok(false);
        }
    }
    let updated = format!("{existing}{block}");
    toml::from_str::<toml::Value>(&updated).map_err(|_| "invalid TOML output")?;
    if apply {
        backup_and_write(path, &existing, &updated)?;
    }
    Ok(true)
}

fn update_json(
    path: &Path,
    server_name: &str,
    entry: &Value,
    apply: bool,
) -> Result<bool, &'static str> {
    let existing = read_existing(path)?;
    let mut conf = if existing.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str::<Value>(&existing).map_err(|_| "invalid JSON config")?
    };
    let root = conf
        .as_object_mut()
        .ok_or("JSON configuration root must be an object")?;
    if root
        .get("mcpServers")
        .and_then(Value::as_object)
        .is_some_and(|servers| servers.contains_key(server_name))
    {
        return Ok(false);
    }
    let servers = root
        .entry("mcpServers".to_owned())
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or("mcpServers must be an object")?;
    servers.insert(server_name.to_owned(), entry.clone());
    let mut rendered = serde_json::to_string_pretty(&conf).map_err(|_| "serialization failed")?;
    rendered.push('\n');
    if apply {
        backup_and_write(path, &existing, &rendered)?;
    }
    Ok(true)
}

fn run(args: &Args) -> Result<(), &'static str> {
    let extra_env = parse_env(&args.env_pairs)?;
    if !atlas_bridge_core::mcp_check::validate_server_name(&args.server_name) {
        return Err("invalid server name");
    }
    let command = atlas_bridge_core::mcp_check::controller_command(args.python.as_deref())?;
    let command_args: &[&str] = if args.python.is_some() {
        &["-m", "atlas_bridge.atlas_mcp"]
    } else {
        &["mcp"]
    };
    let action = if args.apply {
        "updated"
    } else {
        "would update"
    };
    match args.format {
        Format::Toml => {
            let block = render_toml_block(
                &args.server_name,
                &command,
                command_args,
                &args.runtime,
                &extra_env,
            )?;
            let changed = update_toml(&args.config, &args.server_name, &block, args.apply)?;
            if changed {
                println!("{action}: {}", args.config.display());
                if !args.apply {
                    println!("{}", block.trim());
                }
            } else {
                println!("unchanged: {}", args.config.display());
            }
        }
        Format::Json => {
            let entry = build_json_entry(&command, command_args, &args.runtime, &extra_env);
            let changed = update_json(&args.config, &args.server_name, &entry, args.apply)?;
            if changed {
                println!("{action}: {}", args.config.display());
                if !args.apply {
                    let preview = json!({ &args.server_name: entry });
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&preview)
                            .map_err(|_| "serialization failed")?
                    );
                }
            } else {
                println!("unchanged: {}", args.config.display());
            }
        }
    }
    Ok(())
}

pub fn execute(args: std::env::ArgsOs) -> ExitCode {
    let args = Args::parse_from(std::iter::once("atlas-bridge register".into()).chain(args));
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}
