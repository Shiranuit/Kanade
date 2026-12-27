//! How agents reach a running Kanade: a private channel on this computer, never the network.
//!
//! An agent starts `kanade mcp`, which passes its calls on to the running program. So every
//! agent works in the same Kanade, next to the user. Assistants start this for every session,
//! wanted or not, so Kanade itself is only opened once a tool is used.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use interprocess::local_socket::tokio::{Listener, Stream, prelude::*};
use interprocess::local_socket::{GenericNamespaced, ListenerOptions, Name};
use kanade_core::{Error, Result};
use rmcp::ServiceExt;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, ReadHalf, WriteHalf, duplex, split, stdin, stdout};
use tokio::sync::mpsc::{Sender, channel as queue};

use crate::{Studio, lock, tools::{Front, Server}};

/// The channel's name. Each user of the computer has their own.
pub fn channel() -> String {
    std::env::var("KANADE_CHANNEL").unwrap_or_else(|_| {
        let user = std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default();
        format!("kanade-{}", user.chars().filter(|c| c.is_alphanumeric()).collect::<String>())
    })
}

fn name(channel: &str) -> io::Result<Name<'_>> {
    channel.to_ns_name::<GenericNamespaced>()
}

/// Takes the channel. On macOS it is a file that stays when Kanade ends, so one where nobody answers is replaced.
/// Without asking first, a Kanade that runs would lose its agents.
async fn take(channel: &str) -> io::Result<Listener> {
    match ListenerOptions::new().name(name(channel)?).create_tokio() {
        Err(e) if e.kind() == io::ErrorKind::AddrInUse && Stream::connect(name(channel)?).await.is_err_and(|e| e.kind() == io::ErrorKind::ConnectionRefused) => {
            ListenerOptions::new().name(name(channel)?).try_overwrite(true).create_tokio()
        }
        r => r,
    }
}

/// Agents that are connected now.
#[derive(Default)]
pub struct Agents {
    list: Mutex<HashMap<u64, Arc<OnceLock<String>>>>,
    next: AtomicU64,
    left: Mutex<Option<Instant>>,
}

impl Agents {
    pub fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = lock(&self.list).values().map(|w| w.get().cloned().unwrap_or("Agent".into())).collect();
        v.sort();
        v
    }
    /// How long nobody has been connected.
    pub fn alone(&self) -> Duration {
        if lock(&self.list).is_empty() { lock(&self.left).get_or_insert_with(Instant::now).elapsed() } else { Duration::ZERO }
    }
}

/// Lets agents in, on threads of its own. Fails when another Kanade is already running.
pub fn start(studio: Arc<Studio>, channel: String) -> Result<Arc<Agents>> {
    let agents = Arc::new(Agents::default());
    let (told, answer) = mpsc::channel();
    let inside = agents.clone();
    std::thread::spawn(move || {
        let runtime = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
            Ok(r) => r,
            Err(e) => return drop(told.send(Err(e))),
        };
        runtime.block_on(async move {
            let listener = match take(&channel).await {
                Ok(l) => l,
                Err(e) => return drop(told.send(Err(e))),
            };
            let _ = told.send(Ok(()));
            loop {
                match listener.accept().await {
                    Ok(stream) => {
                        tokio::spawn(meet(stream, studio.clone(), inside.clone()));
                    }
                    Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                }
            }
        });
    });
    match answer.recv() {
        Ok(Ok(())) => Ok(agents),
        Ok(Err(e)) => Err(Error(format!("Agents cannot connect, perhaps because Kanade is already running: {e}"))),
        Err(_) => Err(Error("Agents cannot connect".into())),
    }
}

async fn meet(stream: Stream, studio: Arc<Studio>, agents: Arc<Agents>) {
    let server = Server::new(studio);
    let who = server.who.clone();
    let Ok(service) = server.serve(split(stream)).await else { return };
    if let Some(i) = service.peer().peer_info() {
        let _ = who.set(i.client_info.title.clone().unwrap_or_else(|| i.client_info.name.clone()));
    }
    let id = agents.next.fetch_add(1, Relaxed);
    lock(&agents.list).insert(id, who);
    let _ = service.waiting().await;
    lock(&agents.list).remove(&id);
    *lock(&agents.left) = Some(Instant::now());
}

/// Joins an agent on stdin and stdout to Kanade. `launch` starts one when a tool is used and none runs. `patience` says for
/// how many seconds the agent's program lets a tool wait for the user, when that is known.
pub fn bridge(channel: &str, patience: Option<u32>, launch: impl Fn() -> io::Result<()>) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let done = runtime.block_on(relay(channel, patience, launch, stdin(), stdout()));
    // Reading from stdin cannot be interrupted, so nothing waits for it.
    runtime.shutdown_background();
    done.map_err(|e| Error(format!("The connection to Kanade failed: {e}")))
}

enum Said {
    Agent(String),
    AgentLeft,
    Front(String),
    /// With the number of the connection, as an old one may still have something to say.
    Kanade(u64, String),
    KanadeLeft(u64),
}

/// Passes on each line, then `end`.
async fn hear(from: impl AsyncRead + Unpin, to: Sender<Said>, line: impl Fn(String) -> Said, end: Option<Said>) {
    let mut lines = BufReader::new(from).lines();
    while let Ok(Some(l)) = lines.next_line().await {
        if to.send(line(l)).await.is_err() {
            return;
        }
    }
    if let Some(end) = end {
        let _ = to.send(end).await;
    }
}

async fn say(to: &mut (impl AsyncWrite + Unpin), line: &str) -> io::Result<()> {
    to.write_all(format!("{line}\n").as_bytes()).await?;
    to.flush().await
}

type Link = (BufReader<ReadHalf<Stream>>, WriteHalf<Stream>);

/// Connects to a running Kanade and introduces the agent with its own first words.
async fn join(channel: &str, hello: Option<&str>) -> io::Result<Link> {
    let (from, mut to) = split(Stream::connect(name(channel)?).await?);
    let mut from = BufReader::new(from);
    if let Some(hello) = hello {
        say(&mut to, hello).await?;
        // The agent already has its answer from `Front`.
        if from.read_line(&mut String::new()).await? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if hello.contains("\"initialize\"") {
            say(&mut to, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).await?;
        }
    }
    Ok((from, to))
}

/// Like [`join`], but starts Kanade when none is running.
async fn open(channel: &str, hello: Option<&str>, launch: &impl Fn() -> io::Result<()>) -> io::Result<Link> {
    let (began, mut started) = (Instant::now(), false);
    loop {
        match join(channel, hello).await {
            Ok(link) => return Ok(link),
            Err(e) if began.elapsed() > Duration::from_secs(30) => return Err(e),
            Err(_) if !started => {
                launch()?;
                started = true;
            }
            Err(_) => {}
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// An answer to a tool call that never reached its tool, in words the agent can read.
fn failed(id: &Value, why: &str) -> String {
    json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": why}], "isError": true}}).to_string()
}

async fn relay(channel: &str, patience: Option<u32>, launch: impl Fn() -> io::Result<()>, input: impl AsyncRead + Unpin + Send + 'static, mut output: impl AsyncWrite + Unpin) -> io::Result<()> {
    let (tell, mut said) = queue(64);
    tokio::spawn(hear(input, tell.clone(), Said::Agent, Some(Said::AgentLeft)));
    let (near, far) = duplex(1 << 16);
    tokio::spawn(async move {
        if let Ok(s) = Front.serve(split(far)).await {
            let _ = s.waiting().await;
        }
    });
    let (from_front, mut front) = split(near);
    tokio::spawn(hear(from_front, tell.clone(), Said::Front, None));

    let mut hello: Option<String> = None;
    let mut kanade: Option<WriteHalf<Stream>> = None;
    let mut connection = 0;
    // Calls Kanade has not answered yet.
    let mut waiting: Vec<Value> = vec![];
    while let Some(next) = said.recv().await {
        match next {
            Said::AgentLeft => break,
            Said::Front(line) => say(&mut output, &line).await?,
            Said::Kanade(n, line) => {
                if n == connection {
                    if let Ok(v) = serde_json::from_str::<Value>(&line) && v.get("method").is_none() {
                        waiting.retain(|id| *id != v["id"]);
                    }
                    say(&mut output, &line).await?;
                }
            }
            Said::KanadeLeft(n) => {
                if n == connection {
                    kanade = None;
                    for id in waiting.drain(..) {
                        say(&mut output, &failed(&id, "Kanade was closed before it answered. The next call opens it again; unsaved songs may be recoverable, see songs_list")).await?;
                    }
                }
            }
            Said::Agent(mut line) => {
                let mut v: Value = serde_json::from_str(&line).unwrap_or_default();
                if let (Some(n), Some("wait_for_user")) = (patience, v["params"]["name"].as_str()) && let Some(a) = v["params"]["arguments"].as_object_mut() && a.get("seconds").is_none_or(Value::is_null) {
                    a.insert("seconds".into(), n.into());
                    line = v.to_string();
                }
                let method = v["method"].as_str().unwrap_or_default();
                let call = method == "tools/call";
                // Newer agents begin with "server/discover".
                if matches!(method, "initialize" | "server/discover") {
                    hello = Some(line.clone());
                }
                let link = match &kanade {
                    None if call => match open(channel, hello.as_deref(), &launch).await {
                        Ok(l) => Some(l),
                        Err(e) => {
                            say(&mut output, &failed(&v["id"], &format!("Kanade could not be opened: {e}"))).await?;
                            continue;
                        }
                    },
                    // One that is open already shows from the start who is there.
                    None if method == "tools/list" => join(channel, hello.as_deref()).await.ok(),
                    _ => None,
                };
                if let Some((from, to)) = link {
                    kanade = Some(to);
                    connection += 1;
                    let n = connection;
                    tokio::spawn(hear(from, tell.clone(), move |l| Said::Kanade(n, l), Some(Said::KanadeLeft(n))));
                }
                if call || method == "notifications/cancelled" || (method.is_empty() && v.is_object()) {
                    if call {
                        waiting.push(v["id"].clone());
                    }
                    // When this fails, `KanadeLeft` follows and answers the call.
                    if let Some(k) = &mut kanade {
                        let _ = say(k, &line).await;
                    }
                } else {
                    say(&mut front, &line).await?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    #[test]
    fn kanade_opens_only_when_a_tool_is_used() {
        late(false);
        late(true);
    }

    /// `new` uses the handshake without "initialize", as Claude Code does.
    fn late(new: bool) {
        let id = format!("kanade-test-late-{new}-{}", std::process::id());
        let dir = std::env::temp_dir().join(&id);
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let opened = Arc::new(AtomicUsize::new(0));
            let agents = Arc::new(Mutex::new(None));
            let launch = {
                let (opened, agents, dir, id) = (opened.clone(), agents.clone(), dir.clone(), id.clone());
                move || {
                    opened.fetch_add(1, Relaxed);
                    *lock(&agents) = Some(start(Studio::new(&dir), id.clone()).unwrap());
                    Ok(())
                }
            };
            let (near, far) = duplex(1 << 20);
            let (input, output) = split(far);
            tokio::task::LocalSet::new().run_until(async move {
                let channel = id.clone();
                let work = tokio::task::spawn_local(async move { relay(&channel, None, launch, input, output).await });
                let (from, mut to) = split(near);
                let mut from = BufReader::new(from).lines();
                let mut n = 0;
                let mut ask = async |method: &str, mut params: Value| -> Value {
                    n += 1;
                    if new {
                        params["_meta"] = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientInfo": {"name": "Late", "version": "1"}, "io.modelcontextprotocol/clientCapabilities": {}});
                    }
                    say(&mut to, &json!({"jsonrpc": "2.0", "id": n, "method": method, "params": params}).to_string()).await.unwrap();
                    let v: Value = serde_json::from_str(&from.next_line().await.unwrap().unwrap()).unwrap();
                    assert_eq!(v["id"], n);
                    if n == 1 && !new { say(&mut to, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).await.unwrap() }
                    v["result"].clone()
                };
                let hello = if new { ask("server/discover", json!({})).await } else { ask("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "Late", "version": "1"}})).await };
                assert!(hello["instructions"].as_str().unwrap().contains("Kanade"), "{hello}");
                let tools = ask("tools/list", json!({})).await;
                assert!(tools["tools"].as_array().unwrap().iter().any(|t| t["name"] == "song_create"));
                assert_eq!(opened.load(Relaxed), 0, "looking at the tools opens nothing");
                let made = ask("tools/call", json!({"name": "song_create", "arguments": {"name": "First"}})).await;
                assert!(made["content"][0]["text"].as_str().unwrap().starts_with("Song "), "{made}");
                let list = ask("tools/call", json!({"name": "songs_list", "arguments": {}})).await;
                assert!(list["content"][0]["text"].as_str().unwrap().contains("First"));
                assert_eq!(opened.load(Relaxed), 1);
                assert_eq!(lock(&agents).as_ref().unwrap().names(), ["Late"]);
                work.abort();
            }).await;
        });
        let _ = std::fs::remove_dir_all(&dir);
    }
}
