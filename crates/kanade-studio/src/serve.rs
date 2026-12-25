//! How agents reach a running Kanade: a private channel on this computer, never the network.
//!
//! An agent starts `kanade mcp`, which only passes text between the agent and the running
//! program. So every agent works in the same Kanade, next to the user.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use interprocess::local_socket::tokio::{Stream, prelude::*};
use interprocess::local_socket::{GenericNamespaced, ListenerOptions, Name};
use kanade_core::{Error, Result};
use rmcp::ServiceExt;
use tokio::io::{AsyncWriteExt, copy, split, stdin, stdout};

use crate::{Studio, lock, tools::Server};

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

/// Agents that are connected now.
#[derive(Default)]
pub struct Agents {
    list: Mutex<HashMap<u64, String>>,
    next: AtomicU64,
    left: Mutex<Option<Instant>>,
}

impl Agents {
    pub fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = lock(&self.list).values().cloned().collect();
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
            let listener = match name(&channel).and_then(|n| ListenerOptions::new().name(n).create_tokio()) {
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
    let Ok(service) = Server::new(studio).serve(split(stream)).await else { return };
    let who = service.peer().peer_info().map_or("Agent".to_string(), |i| i.client_info.title.clone().unwrap_or_else(|| i.client_info.name.clone()));
    let id = agents.next.fetch_add(1, Relaxed);
    lock(&agents.list).insert(id, who);
    let _ = service.waiting().await;
    lock(&agents.list).remove(&id);
    *lock(&agents.left) = Some(Instant::now());
}

/// Joins an agent on stdin and stdout to the running Kanade. `launch` starts one when none runs.
pub fn bridge(channel: &str, launch: impl FnOnce() -> io::Result<()>) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let done = runtime.block_on(async {
        let mut launch = Some(launch);
        let began = Instant::now();
        let stream = loop {
            match Stream::connect(name(channel)?).await {
                Ok(s) => break s,
                Err(e) if began.elapsed() > Duration::from_secs(30) => return Err(e),
                Err(_) => {
                    if let Some(start) = launch.take() {
                        start()?;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        };
        let (mut from, mut to) = split(stream);
        let (mut input, mut output) = (stdin(), stdout());
        tokio::select! {
            r = copy(&mut input, &mut to) => r.map(|_| ()),
            r = async {
                // Passed on at once: an agent waits for each line.
                let mut buffer = vec![0u8; 65536];
                loop {
                    let n = tokio::io::AsyncReadExt::read(&mut from, &mut buffer).await?;
                    if n == 0 { return Ok(()); }
                    output.write_all(&buffer[..n]).await?;
                    output.flush().await?;
                }
            } => r,
        }
    });
    // Reading from stdin cannot be interrupted, so nothing waits for it.
    runtime.shutdown_background();
    done.map_err(|e| Error(format!("The connection to Kanade failed: {e}")))
}
