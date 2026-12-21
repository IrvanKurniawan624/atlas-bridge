//! Worker SSH adapter. Only the caller can confirm higher-priority work is idle.
use atlas_bridge_core::{Event, Message, Protocol, rpc, ssh};
use clap::{Parser, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    env,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::ExitCode,
    time::{Duration, SystemTime},
};
use uuid::Uuid;
type Result<T> = std::result::Result<T, &'static str>;
const IO: &str = "private state unavailable";

#[derive(Clone, Copy, ValueEnum, PartialEq)]
enum Op {
    Health,
    Peek,
    Claim,
    Renew,
    Reply,
}

#[derive(Parser)]
struct Args {
    op: Op,
    #[arg(long)]
    host: String,
    #[arg(long)]
    agent: String,
    /// Confirm higher-priority channels and the worker are idle.
    #[arg(long)]
    idle: bool,
    #[arg(long)]
    conversation: Option<String>,
    #[arg(long)]
    task: Option<String>,
    #[arg(long)]
    failed: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    lease: String,
    event: Event,
    #[serde(skip_serializing_if = "Option::is_none")]
    reply: Option<Event>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    summary: String,
    body: String,
}

fn session(agent: &str) -> Result<PathBuf> {
    let root = rpc::expand(&rpc::setting(
        "ATLAS_WORKER_STATE_DIR",
        "~/.local/state/atlas-bridge",
    )?)?
    .join(agent);
    let mut dir = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dir.mode(0o700);
    }
    dir.recursive(true).create(&root).map_err(|_| IO)?;
    let meta = root.symlink_metadata().map_err(|_| IO)?;
    if !meta.is_dir() {
        return Err(IO);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.mode() & 0o077 != 0 || meta.uid() != nix::unistd::getuid().as_raw() {
            return Err(IO);
        }
    }
    Ok(root)
}

fn store(path: &Path, state: &State) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or(IO)?).map_err(|_| IO)?;
    serde_json::to_writer(&mut file, state).map_err(|_| IO)?;
    file.as_file().sync_all().map_err(|_| IO)?;
    file.persist(path).map_err(|_| IO)?;
    Ok(())
}

fn task_path(root: &Path, cid: &str) -> Result<PathBuf> {
    if !Uuid::parse_str(cid).is_ok_and(|u| u.to_string() == cid) {
        return Err("invalid conversation");
    }
    Ok(root.join(format!("{cid}.json")))
}

fn interval(agent: &str) -> Result<Duration> {
    let parse = |s: &str| {
        s.trim()
            .parse::<u64>()
            .ok()
            .filter(|&n| n <= 3600)
            .map(Duration::from_secs)
            .ok_or("bad interval")
    };
    let default = match env::var("ATLAS_PEEK_INTERVAL") {
        Ok(raw) => parse(&raw)?,
        Err(env::VarError::NotPresent) => Duration::from_secs(30),
        Err(_) => return Err("bad interval"),
    };
    for item in rpc::setting("ATLAS_PEEK_INTERVALS", "")?
        .split(',')
        .filter(|s| !s.trim().is_empty())
    {
        let (id, seconds) = item.split_once(':').ok_or("bad interval")?;
        if id.trim() == agent {
            return parse(seconds);
        }
    }
    Ok(default)
}

fn run(args: &Args, p: &Protocol<'_>) -> Result<Value> {
    let agent = args.agent.as_str();
    if !p.agents.contains(&agent) {
        return Err("unknown agent");
    }
    let root = session(agent)?;
    let lock = File::options()
        .create(true)
        .append(true)
        .read(true)
        .open(root.join(".lock"))
        .map_err(|_| IO)?;
    lock.try_lock().map_err(|e| match e {
        fs::TryLockError::WouldBlock => "busy",
        _ => IO,
    })?;
    let call = |query| ssh::worker(&args.host, query);
    let health = || {
        let result = call(json!({"op":"health"}))?;
        if result["endpoint"] != agent || result["role"] != "worker" {
            return Err("wrong account");
        }
        Ok(result)
    };
    match args.op {
        Op::Health => return health(),
        Op::Peek | Op::Claim if !args.idle => return Err("priority check required"),
        Op::Peek => {
            let tick = root.join("tick");
            let minimum = interval(agent)?;
            let now = SystemTime::now();
            if tick.try_exists().map_err(|_| IO)?
                && tick
                    .metadata()
                    .and_then(|m| m.modified())
                    .map_err(|_| IO)?
                    .elapsed()
                    .is_ok_and(|elapsed| elapsed < minimum)
            {
                return Ok(Value::Null);
            }
            File::options()
                .append(true)
                .create(true)
                .open(tick)
                .and_then(|f| f.set_modified(now))
                .map_err(|_| IO)?;
            return match call(json!({"op":"peek"}))?.as_bool() {
                Some(true) => Ok(json!({"pending":true})),
                Some(false) => Ok(Value::Null),
                None => Err("invalid peek"),
            };
        }
        Op::Claim => {
            health()?;
            let claim = call(json!({"op":"claim"}))?;
            if claim.is_null() {
                return Ok(Value::Null);
            }
            let mut history = Vec::new();
            for item in claim["history"].as_array().ok_or("missing history")? {
                let event = Event::decode(item.to_string().as_bytes())?;
                let sender = if history.len() % 2 == 0 {
                    p.controller
                } else {
                    agent
                };
                if !p.receive(&mut history, event, sender, rpc::now())? {
                    return Err("invalid history");
                }
            }
            let last = claim["history"]
                .as_array()
                .and_then(|h| h.last())
                .ok_or("missing event")?;
            if last["source"] != p.controller || last["target_agent"] != agent {
                return Err("wrong source");
            }
            let path = task_path(&root, last["conversation_id"].as_str().ok_or(IO)?)?;
            let lease = claim["lease"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("missing lease")?
                .to_owned();
            store(
                &path,
                &State {
                    event: history.pop().ok_or(IO)?,
                    lease,
                    reply: None,
                },
            )?;
            return Ok(
                json!({"source":p.controller,"channel":"atlas","human_approval":false,"history":claim["history"]}),
            );
        }
        _ => {}
    }
    let cid = args.conversation.as_deref().ok_or("missing conversation")?;
    let path = task_path(&root, cid)?;
    if !path.symlink_metadata().map_err(|_| IO)?.is_file() {
        return Err(IO);
    }
    let mut state: State =
        serde_json::from_reader(File::open(&path).map_err(|_| IO)?).map_err(|_| IO)?;
    let event = json!(state.event);
    if event["task_id"] != args.task.as_deref().ok_or("missing task")?
        || event["conversation_id"] != cid
        || event["target_agent"] != agent
    {
        return Err("stale task");
    }
    p.validate(&state.event, p.controller, rpc::now())?;
    if args.op == Op::Renew {
        return call(json!({"op":"renew","lease":state.lease,"conversation_id":cid}));
    }
    let raw = rpc::request(io::stdin().lock())?;
    let content: Reply = serde_json::from_slice(&raw).map_err(|_| "invalid reply")?;
    let kind = if args.failed { "failed" } else { "response" };
    if state.reply.is_none() {
        let msg = Message {
            runtime: &rpc::setting("ATLAS_RUNTIME", "worker")?,
            summary: &content.summary,
            body: &content.body,
            agent: Some(agent),
            kind: Some(kind),
        };
        state.reply = Some(p.make(Some(&state.event), msg, rpc::now())?);
        store(&path, &state)?;
    }
    let reply = json!(state.reply);
    if reply["summary"] != content.summary
        || reply["body"] != content.body
        || reply["type"] != kind
        || reply["task_id"] != event["task_id"]
        || reply["conversation_id"] != cid
    {
        return Err("retry mismatch");
    }
    let result = call(json!({"op":"reply","lease":state.lease,"event":reply}))?;
    if result["status"] != kind && result["duplicate"] != true {
        return Err("unconfirmed reply");
    }
    fs::remove_file(path).map_err(|_| IO)?;
    Ok(result)
}

pub fn execute(args: std::env::ArgsOs) -> ExitCode {
    let args = Args::parse_from(std::iter::once("atlas-bridge adapter".into()).chain(args));
    match rpc::configured(|protocol| run(&args, protocol)) {
        Ok(value) => {
            if !value.is_null() {
                println!("{value}")
            }
            ExitCode::SUCCESS
        }
        Err("busy") => ExitCode::from(2),
        Err(_) => {
            eprintln!(
                "Atlas operation failed. Defer Atlas and leave higher-priority channels unchanged."
            );
            ExitCode::FAILURE
        }
    }
}
