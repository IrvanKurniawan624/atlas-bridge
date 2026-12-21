//! Controller CLI for prepared event files and the two restricted SSH routes.
use atlas_bridge_core::{Event, Message, Protocol, queue::MAX_REQUEST_BYTES, rpc, ssh::Route};
use chrono::{DateTime, Utc};
use clap::{Parser, ValueEnum};
use serde_json::{Value, json};
use std::{
    fs::{File, OpenOptions},
    io::Read,
    path::PathBuf,
    process::ExitCode,
    thread,
    time::{Duration, Instant, SystemTime},
};
use uuid::Uuid;

#[derive(Clone, Copy, ValueEnum)]
enum Operation {
    Prepare,
    Send,
    Read,
    List,
    Wait,
}

#[derive(Parser)]
#[command(about = "Prepare or exchange Atlas Bridge events using restricted SSH")]
struct Args {
    agent: String,
    operation: Operation,
    #[arg(long)]
    runtime: Option<String>,
    #[arg(long)]
    summary: Option<String>,
    #[arg(long)]
    body: Option<String>,
    #[arg(long)]
    conversation: Option<String>,
    #[arg(long)]
    event: Option<PathBuf>,
    #[arg(long)]
    handover: bool,
    #[arg(long, default_value_t = 60, allow_negative_numbers = true)]
    seconds: i64,
    #[arg(long)]
    ssh_prefix: Option<String>,
    /// Use ATLAS_SSH_TARGET and ATLAS_SSH_KEY instead of a per-worker alias.
    #[arg(long, conflicts_with = "ssh_prefix")]
    gateway: bool,
}

type Result<T> = std::result::Result<T, &'static str>;

fn now() -> DateTime<Utc> {
    let time = DateTime::<Utc>::from(SystemTime::now());
    DateTime::from_timestamp(time.timestamp(), 0).unwrap_or(time)
}

fn run(args: &Args, protocol: &Protocol<'_>) -> Result<Value> {
    let agent = args.agent.as_str();
    if !protocol.agents.contains(&agent) {
        return Err("unknown agent");
    }
    let call = |query| {
        let route = if args.gateway {
            Route::Gateway
        } else {
            Route::Alias(args.ssh_prefix.as_deref())
        };
        protocol.ssh(route, agent, query)
    };
    let read = || {
        let id = args
            .conversation
            .as_deref()
            .ok_or("--conversation required")?;
        if !Uuid::parse_str(id).is_ok_and(|u| u.to_string() == id) {
            return Err("invalid conversation");
        }
        call(json!({"op":"read","conversation_id":id}))
    };
    let path = || args.event.as_ref().ok_or("--event required");
    match args.operation {
        Operation::Prepare => {
            let path = path()?;
            let msg = Message {
                agent: Some(agent),
                kind: Some(if args.handover { "handover" } else { "request" }),
                runtime: args.runtime.as_deref().ok_or("--runtime required")?,
                summary: args.summary.as_deref().ok_or("--summary required")?,
                body: args.body.as_deref().ok_or("--body required")?,
            };
            let previous = if let Some(cid) = &args.conversation {
                let response = read()?;
                let last = response["history"]
                    .as_array()
                    .and_then(|events| events.last())
                    .ok_or("missing history")?;
                if last["source"] != agent || last["conversation_id"] != *cid {
                    return Err("expected reply for this conversation");
                }
                Some(Event::decode(last.to_string().as_bytes())?)
            } else {
                None
            };
            let event = protocol.make(previous.as_ref(), msg, now())?;
            let data = serde_json::to_value(event).map_err(|_| "event encoding")?;
            let mut options = OpenOptions::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options
                .write(true)
                .create_new(true)
                .open(path)
                .map_err(|_| "cannot create exclusive event file")?;
            serde_json::to_writer(&mut file, &data).map_err(|_| "cannot save event")?;
            file.sync_all().map_err(|_| "cannot sync event")?;
            Ok(json!({"conversation_id":data["conversation_id"],"task_id":data["task_id"]}))
        }
        Operation::Send => {
            let mut bytes = Vec::new();
            File::open(path()?)
                .and_then(|f| f.take(MAX_REQUEST_BYTES as u64 + 1).read_to_end(&mut bytes))
                .map_err(|_| "cannot read event")?;
            if bytes.len() > MAX_REQUEST_BYTES {
                return Err("oversized event");
            }
            let event = Event::decode(&bytes)?;
            protocol.validate(&event, protocol.controller, now())?;
            let query = json!({"op":"send","event":event});
            if query["event"]["target_agent"] != agent {
                return Err("wrong agent");
            }
            call(query)
        }
        Operation::List => call(json!({"op":"list"})),
        Operation::Read => read(),
        Operation::Wait => {
            let end = Instant::now() + Duration::from_secs(args.seconds.clamp(0, 300) as u64);
            loop {
                let response = read()?;
                if !matches!(response["status"].as_str(), Some("pending" | "claimed"))
                    || Instant::now() >= end
                {
                    return Ok(response);
                }
                thread::sleep(
                    end.saturating_duration_since(Instant::now())
                        .min(Duration::from_secs(5)),
                );
            }
        }
    }
}

pub fn execute(args: std::env::ArgsOs) -> ExitCode {
    let args = Args::parse_from(std::iter::once("atlas-bridge client".into()).chain(args));
    match rpc::configured(|p| run(&args, p)) {
        Ok(response) => {
            println!("{response}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
