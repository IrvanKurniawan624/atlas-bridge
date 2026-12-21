//! Tool behavior shared by the private demo queue and the SSH gateway.
use atlas_bridge_core::{Event, Message, Protocol, rpc, ssh::Route};
use serde_json::{Value, json};
use std::{
    env,
    fs::File,
    io::Read,
    path::{Component, Path},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use uuid::Uuid;

type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "Invalid argument";
const MISSING: &str = "Invalid bridge response";

pub struct Bridge {
    pub demo: Option<Mutex<TempDir>>,
}

fn field<'a>(args: &'a Value, name: &str) -> Result<&'a str> {
    args[name].as_str().ok_or(INVALID)
}

fn id(args: &Value, name: &str) -> Result<Uuid> {
    Uuid::parse_str(field(args, name)?).map_err(|_| "Invalid UUID")
}

fn latest(row: &Value) -> Result<&Value> {
    row["history"]
        .as_array()
        .and_then(|h| h.last())
        .ok_or(MISSING)
}

fn context(topic: &str) -> Result<Value> {
    const ERROR: &str = "Reference note unavailable";
    let root = rpc::expand(&rpc::setting("ATLAS_VAULT", "")?)?
        .canonicalize()
        .map_err(|_| ERROR)?;
    let labels = if topic == "startup" {
        vec!["start", "current"]
    } else {
        vec![topic]
    };
    let mut result = json!({});
    for label in labels {
        let key = format!("ATLAS_NOTE_{}", label.to_ascii_uppercase());
        let relative = env::var_os(key).unwrap_or_else(|| format!("{label}.md").into());
        if Path::new(&relative)
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(ERROR);
        }
        let path = root.join(relative).canonicalize().map_err(|_| ERROR)?;
        if !path.starts_with(&root) || !path.is_file() {
            return Err(ERROR);
        }
        let mut buf = Vec::new();
        File::open(path)
            .and_then(|f| f.take(65537).read_to_end(&mut buf))
            .map_err(|_| ERROR)?;
        if buf.len() > 65536 {
            return Err("Note exceeds 64 KiB");
        }
        let text = std::str::from_utf8(&buf).map_err(|_| ERROR)?;
        result[label] = json!(
            text.trim_start_matches('\u{feff}')
                .replace("\r\n", "\n")
                .replace('\r', "\n")
        );
    }
    Ok(result)
}

impl Bridge {
    fn call(&self, p: &Protocol<'_>, agent: &str, query: Value) -> Result<Value> {
        let Some(demo) = &self.demo else {
            return p.ssh(Route::Gateway, agent, query);
        };
        let dir = demo.lock().map_err(|_| "Demo unavailable")?;
        let dispatch =
            |role: &str, q: &Value| p.dispatch(dir.path(), agent, role, q.to_string().as_bytes());
        let mut result = dispatch("atlas", &query)?;
        if query["op"] == "send" && result["duplicate"] == false {
            let claim = dispatch("worker", &json!({"op":"claim"}))?;
            let last = latest(&claim)?;
            let request = Event::decode(last.to_string().as_bytes())?;
            let reply = p.make(
                Some(&request),
                Message {
                    runtime: "echo",
                    summary: "Echo",
                    body: field(last, "body")?,
                    agent: Some(agent),
                    kind: None,
                },
                rpc::now(),
            )?;
            let response = dispatch(
                "worker",
                &json!({"op":"reply","event":reply,"lease":claim["lease"]}),
            )?;
            result["status"] = response["status"].clone();
        }
        Ok(result)
    }

    fn read(&self, p: &Protocol<'_>, agent: &str, cid: &str) -> Result<Value> {
        let row = self.call(p, agent, json!({"op":"read","conversation_id":cid}))?;
        if latest(&row)?["conversation_id"] != cid || !row["status"].is_string() {
            return Err(MISSING);
        }
        Ok(row)
    }

    fn submit(&self, p: &Protocol<'_>, agent: &str, args: &Value, follow: bool) -> Result<Value> {
        let uid = id(args, "request_id")?;
        if uid.get_version() != Some(uuid::Version::Random)
            || uid.get_variant() != uuid::Variant::RFC4122
        {
            return Err("Use a new UUIDv4");
        }
        let task = uid.to_string();
        let cid = if follow {
            id(args, "conversation_id")?
        } else {
            Uuid::new_v5(&uid, agent.as_bytes())
        }
        .to_string();
        let summary = field(args, "summary")?;
        let body = field(args, "body")?;
        let duplicate = |row: &Value| -> Result<Option<Value>> {
            for old in row["history"].as_array().ok_or(MISSING)? {
                if old["source"] == p.controller && old["task_id"] == task {
                    if old["summary"] != summary || old["body"] != body {
                        return Err("Request ID already used");
                    }
                    return Ok(Some(
                        json!({"conversation_id":cid,"task_id":task,"status":row["status"],"duplicate":true}),
                    ));
                }
            }
            Ok(None)
        };
        let previous = if follow {
            let row = self.read(p, agent, &cid)?;
            if let Some(result) = duplicate(&row)? {
                return Ok(result);
            }
            let last = latest(&row)?;
            if last["source"] != agent || last["type"] != "response" {
                return Err("Wait for the outstanding agent reply");
            }
            Some(Event::decode(last.to_string().as_bytes())?)
        } else {
            None
        };
        let runtime = rpc::setting("ATLAS_RUNTIME", "cli")?;
        let event = p.make(
            previous.as_ref(),
            Message {
                runtime: &runtime,
                summary,
                body,
                agent: Some(agent),
                kind: Some(if follow { "handover" } else { "request" }),
            },
            rpc::now(),
        )?;
        let mut event = json!(event);
        event["task_id"] = json!(task);
        event["event_id"] = json!(Uuid::new_v5(&uid, cid.as_bytes()).to_string());
        event["conversation_id"] = json!(cid);
        event["idempotency_key"] = json!(format!("{}:{}", task, event["turn"]));
        // A lost acknowledgement triggers a read only. Never replay the write here.
        match self.call(p, agent, json!({"op":"send","event":event})) {
            Ok(result) if result["status"].is_string() && result["duplicate"].is_boolean() => Ok(
                json!({"conversation_id":cid,"task_id":task,"status":result["status"],"duplicate":result["duplicate"]}),
            ),
            _ => {
                let row = self.read(p, agent, &cid).map_err(
                    |_| "Unconfirmed. Check status before retrying with the same request ID",
                )?;
                duplicate(&row)?.ok_or("Request not confirmed or ID conflict")
            }
        }
    }

    pub fn run(&self, p: &Protocol<'_>, name: &str, args: &Value) -> Result<Value> {
        match name {
            "atlas_context" => {
                let topic = args["topic"].as_str().unwrap_or("startup");
                if self.demo.is_some() {
                    return Ok(
                        json!({"demo":"Offline echo simulation. No SSH, models or reference files are connected."}),
                    );
                }
                return context(topic);
            }
            "new_request_id" => return Ok(json!(Uuid::new_v4().to_string())),
            "list_agents" => {
                let mut routes = json!({});
                for &agent in p.agents {
                    let result = if args["probe"] == true {
                        self.call(p, agent, json!({"op":"health"}))
                    } else {
                        Ok(json!("configured"))
                    };
                    routes[agent] = match result {
                        Ok(endpoint) => {
                            json!({"endpoint":endpoint,"worker_runtime":if self.demo.is_some(){"demo-echo"}else{"unverified"}})
                        }
                        Err(e) => json!({"error":e}),
                    };
                }
                return Ok(routes);
            }
            _ => {}
        }
        let agent = field(args, "agent")?;
        if !p.agents.contains(&agent) {
            return Err("Unknown agent");
        }
        match name {
            "send_request" | "handover" => return self.submit(p, agent, args, name == "handover"),
            "list_conversations" => return self.call(p, agent, json!({"op":"list"})),
            _ => {}
        }
        let cid = id(args, "conversation_id")?.to_string();
        let read = || self.read(p, agent, &cid);
        match name{
            "read_conversation"=>read(),
            "check_status"=>{
                let row=read()?;
                let last=latest(&row)?;
                Ok(json!({"status":row["status"],"task_id":last["task_id"],"turn":last["turn"],"expires_at":last["expires_at"]}))
            }
            "cancel_task"=>self.call(p,agent,json!({"op":"cancel","conversation_id":cid,"task_id":id(args,"task_id")?.to_string()})),
            "wait_for_response"=>{
                let secs=args["seconds"].as_i64().unwrap_or(25).clamp(0,45);
                let deadline=Instant::now()+Duration::from_secs(secs as u64);
                loop{
                    let row=match read(){
                        Err("SSH timeout"|"transient SSH failure") if deadline.saturating_duration_since(Instant::now())>=Duration::from_secs(2)=>{
                            thread::sleep(Duration::from_secs(1));read()?
                        }
                        result=>result?,
                    };
                    if !matches!(row["status"].as_str(),Some("pending"|"claimed")) || Instant::now()>=deadline{return Ok(row)}
                    thread::sleep(deadline.saturating_duration_since(Instant::now()).min(Duration::from_secs(5)));
                }
            }
            _=>Err("Unknown tool"),
        }
    }
}
