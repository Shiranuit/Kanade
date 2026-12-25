//! One song's sound. A thread of its own follows every change to the song.

use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use kanade_core::{Author, Id, Song, file};
use kanade_engine::{Player, Shared};
use kanade_plugins::Plugins;

use crate::lock;

#[derive(Debug, Clone, Default)]
pub struct Status {
    pub playing: bool,
    pub beat: f64,
    /// Name of the sound output, or why there is none.
    pub device: String,
    /// Samples per second.
    pub rate: u32,
    /// Part of the available time used, 0 to 1.
    pub load: f32,
    /// What could not be loaded, or has stopped working.
    pub problems: Vec<String>,
    /// Which level display belongs to which mixer track, and which unit to which effect.
    pub meters: Vec<(Id, usize)>,
    pub units: Vec<(Id, usize)>,
}

enum Message {
    Play(Option<f64>),
    Stop,
    Seek(f64),
    Key(Id, u8, Option<f32>),
    Reopen(Id),
    /// Answers once the newest version of the song is playing.
    Ready(mpsc::Sender<Vec<String>>),
}

pub struct Live {
    send: Mutex<mpsc::Sender<Message>>,
    pub plugins: Plugins,
    status: Arc<Mutex<Status>>,
    shared: Arc<Mutex<Option<Arc<Shared>>>>,
}

impl Live {
    pub(crate) fn start(song: Arc<Song>) -> Arc<Self> {
        let (send, inbox) = mpsc::channel();
        let live = Arc::new(Self { send: Mutex::new(send), plugins: Plugins::default(), status: Arc::default(), shared: Arc::default() });
        let (plugins, status, shared) = (live.plugins.clone(), live.status.clone(), live.shared.clone());
        std::thread::spawn(move || run(&song, &inbox, &plugins, &status, &shared));
        live
    }

    fn tell(&self, m: Message) {
        let _ = lock(&self.send).send(m);
    }
    /// From a beat, or from where it stands.
    pub fn play(&self, from: Option<f64>) {
        self.tell(Message::Play(from));
    }
    pub fn stop(&self) {
        self.tell(Message::Stop);
    }
    pub fn seek(&self, beat: f64) {
        self.tell(Message::Seek(beat));
    }
    /// Presses a key on an instrument, or lets go of it when `velocity` is `None`.
    pub fn key(&self, channel: Id, pitch: u8, velocity: Option<f32>) {
        self.tell(Message::Key(channel, pitch, velocity));
    }
    /// Starts a crashed plugin again.
    pub fn reopen(&self, owner: Id) {
        self.tell(Message::Reopen(owner));
    }
    /// Waits until the newest version of the song is loaded. Returns what went wrong.
    pub fn ready(&self) -> Vec<String> {
        let (send, answer) = mpsc::channel();
        self.tell(Message::Ready(send));
        answer.recv_timeout(Duration::from_secs(120)).unwrap_or_else(|_| vec!["The song is still loading".into()])
    }
    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }
    pub fn shared(&self) -> Option<Arc<Shared>> {
        lock(&self.shared).clone()
    }

    /// Brings settings changed inside plugins into the song.
    pub(crate) fn collect(&self, song: &Song, author: &Author) {
        collect(song, &self.plugins, author);
    }
}

fn collect(song: &Song, plugins: &Plugins, author: &Author) {
    for (owner, remote) in plugins.all() {
        if let Ok(Some(state)) = remote.changed_state() {
            let mut session = song.lock();
            let label = format!("Change the sound of {}", remote.name);
            let _ = session.drag(author.clone(), &format!("plugin {owner}"), &label, |p| {
                file::set_plugin_state(p, owner, state);
                Ok(())
            });
        }
    }
}

fn run(song: &Song, inbox: &mpsc::Receiver<Message>, plugins: &Plugins, status: &Mutex<Status>, shared: &Mutex<Option<Arc<Shared>>>) {
    let mut player = match Player::open(Box::new(plugins.clone())) {
        Ok(p) => p,
        Err(e) => {
            // Without a sound output the song can still be edited and exported.
            lock(status).device = e.0.clone();
            for m in inbox {
                if let Message::Ready(answer) = m {
                    let _ = answer.send(vec![e.0.clone()]);
                }
            }
            return;
        }
    };
    *lock(shared) = Some(player.shared.clone());
    lock(status).device = player.device.clone();
    lock(status).rate = player.rate;
    let (mut seen, mut waiting, mut looked) = (0, vec![], Instant::now());
    let mut again = false;
    loop {
        let first = match inbox.recv_timeout(Duration::from_millis(20)) {
            Ok(m) => Some(m),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let messages: Vec<Message> = first.into_iter().chain(inbox.try_iter()).collect();
        for m in &messages {
            if let Message::Reopen(owner) = m {
                player.builder.reopen(*owner);
                again = true;
            }
        }
        let (revision, project) = {
            let s = song.lock();
            (s.revision(), s.project().clone())
        };
        if revision != seen || again {
            player.update(&project);
            (seen, again) = (revision, false);
            let mut s = lock(status);
            s.problems = player.builder.problems.clone();
            s.meters = project.mixer.iter().filter_map(|t| Some((t.id, player.builder.meter(t.id)?))).collect();
            s.units = project.mixer.iter().flat_map(|t| &t.effects).filter_map(|e| Some((e.id, player.builder.slot(e.id)?))).collect();
        }
        for m in messages {
            match m {
                Message::Play(from) => {
                    if let Some(b) = from {
                        player.seek(&project, b);
                    }
                    player.play();
                }
                Message::Stop => player.stop(),
                Message::Seek(b) => player.seek(&project, b),
                Message::Key(channel, pitch, velocity) => player.key(channel, pitch, velocity),
                Message::Ready(answer) => waiting.push(answer),
                Message::Reopen(_) => {}
            }
        }
        {
            let mut s = lock(status);
            s.playing = player.is_playing();
            s.beat = player.beat(&project);
            s.load = player.shared.load.load(Relaxed) as f32 / 1000.0;
            waiting.drain(..).for_each(|a: mpsc::Sender<Vec<String>>| drop(a.send(s.problems.clone())));
        }
        if looked.elapsed() > Duration::from_millis(700) {
            looked = Instant::now();
            collect(song, plugins, &Author::User);
            for (owner, remote) in plugins.all() {
                if !remote.is_alive() {
                    let text = format!("{} has crashed. The song goes on without it until it is reopened", remote.name);
                    let mut s = lock(status);
                    if !s.problems.contains(&text) {
                        s.problems.push(text);
                    }
                } else if player.builder.set_latency(owner, remote.latency()) {
                    again = true;
                }
            }
        }
    }
    drop(player);
    plugins.clear();
}
