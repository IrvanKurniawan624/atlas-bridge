//! Socket-activated Linux mailbox and local worker client.
use crate::{Protocol, Result, rpc};
use nix::{
    poll::{PollFd, PollFlags, poll},
    sys::socket::{getsockopt, sockopt::PeerCredentials},
    unistd::{User, alarm, getuid},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env,
    io::{self, BufReader, Write},
    os::{
        fd::AsFd,
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixStream},
    },
    time::Duration,
};

fn socket_name() -> Result<String> {
    let name = match env::var("ATLAS_SOCKET_NAME") {
        Ok(v) => v.trim().to_owned(),
        Err(env::VarError::NotPresent) => "atlas-bridge-v1".into(),
        Err(_) => return Err("invalid socket"),
    };
    if name.is_empty() || name.len() > 100 {
        return Err("invalid socket");
    }
    Ok(name)
}

fn uid(name: &str) -> Result<u32> {
    if !name
        .as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    {
        return Err("invalid account");
    }
    Ok(User::from_name(name)
        .map_err(|_| "lookup failed")?
        .ok_or("unknown account")?
        .uid
        .as_raw())
}

fn peer(stream: &UnixStream, seconds: u64) -> Result<u32> {
    let timeout = Some(Duration::from_secs(seconds));
    stream
        .set_read_timeout(timeout)
        .map_err(|_| "read timeout")?;
    stream
        .set_write_timeout(timeout)
        .map_err(|_| "write timeout")?;
    getsockopt(stream, PeerCredentials)
        .map(|cred| cred.uid())
        .map_err(|_| "unknown peer")
}

pub fn serve(protocol: &Protocol<'_>, mut args: env::ArgsOs) -> Result<()> {
    if args.next().is_some()
        || env::var("LISTEN_PID").ok() != Some(std::process::id().to_string())
        || env::var("LISTEN_FDS").as_deref() != Ok("1")
        || env::var_os("LISTEN_FDS_FIRST_FD").is_some()
    {
        return Err("expected socket activation");
    }
    let mut accounts = HashMap::new();
    for &agent in protocol.agents {
        if accounts.insert(uid(agent)?, agent).is_some() {
            return Err("duplicate UID");
        }
    }
    let root = rpc::queue_root()?;
    let listener = listenfd::ListenFd::from_env()
        .take_unix_listener(0)
        .map_err(|_| "listener")?
        .ok_or("listener")?;
    if listener
        .local_addr()
        .map_err(|_| "listener")?
        .as_abstract_name()
        != Some(socket_name()?.as_bytes())
    {
        return Err("wrong listener");
    }
    listener.set_nonblocking(true).map_err(|_| "listener")?;
    loop {
        let mut fds = [PollFd::new(listener.as_fd(), PollFlags::POLLIN)];
        if poll(&mut fds, 45000u16).map_err(|_| "poll")? == 0 {
            return Ok(());
        }
        let (mut stream, _) = match listener.accept() {
            Ok(pair) => pair,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
            Err(_) => return Err("accept"),
        };
        // This service handles one connection at a time. A new watchdog
        // thread per request can exhaust systemd TasksMax during bursts.
        alarm::set(7);
        let result = (|| {
            let id = peer(&stream, 3)?;
            let agent = accounts.get(&id).ok_or("unknown worker")?;
            let raw = rpc::request(BufReader::new(&stream))?;
            protocol.dispatch(&root, agent, "worker", &raw)
        })();
        let _ = writeln!(
            stream,
            "{}",
            rpc::envelope(result, "Worker request rejected")
        );
        alarm::cancel();
    }
}

pub fn client(protocol: &Protocol<'_>, mut args: env::ArgsOs) -> Result<Value> {
    let account = User::from_uid(getuid())
        .map_err(|_| "account")?
        .ok_or("account")?;
    if !protocol.agents.contains(&account.name.as_str()) {
        return Err("unknown worker");
    }
    let mut raw = match args
        .next()
        .map(|s| s.into_string().map_err(|_| "unknown operation"))
        .transpose()?
        .as_deref()
    {
        Some(op @ ("health" | "peek" | "claim")) => json!({"op":op}).to_string().into_bytes(),
        None => rpc::request(io::stdin().lock())?,
        _ => return Err("unknown operation"),
    };
    if args.next().is_some() {
        return Err("unexpected argument");
    }
    let query: Value = serde_json::from_slice(&raw).map_err(|_| "invalid request")?;
    if !raw.ends_with(b"\n") {
        raw.push(b'\n')
    }
    if raw.len() > crate::queue::MAX_REQUEST_BYTES {
        return Err("oversized request");
    }
    let expected = uid(&rpc::setting("ATLAS_SERVER_USER", "")?)?;
    let addr = SocketAddr::from_abstract_name(socket_name()?).map_err(|_| "socket")?;
    let _deadline = rpc::deadline(4);
    let mut stream = UnixStream::connect_addr(&addr).map_err(|_| "connection failed")?;
    if peer(&stream, 4)? != expected {
        return Err("unexpected server UID");
    }
    stream.write_all(&raw).map_err(|_| "send failed")?;
    let response = rpc::line(BufReader::new(stream), rpc::MAX_RESPONSE_BYTES)?;
    let reply: Value = serde_json::from_slice(&response).map_err(|_| "invalid response")?;
    if !reply["ok"].is_boolean()
        || (reply["ok"] == true
            && query["op"] == "health"
            && reply["result"]["endpoint"] != account.name)
    {
        return Err("invalid response");
    }
    Ok(reply)
}
