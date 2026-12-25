//! One song's sound. A thread of its own follows every change to the song.

use std::collections::HashMap;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use kanade_core::{Author, Content, Error, Id, Project, Result, Song, TempoPoint, fail, file};
use kanade_engine::{Player, Recorder, Sample, Shared};
use kanade_plugins::Plugins;

use crate::kept::Kept;
use crate::settings::Shelf;
use crate::lock;

#[derive(Debug, Clone, Default)]
pub struct Status {
    pub playing: bool,
    /// Place in the song, which stays where it is while a pattern is played alone.
    pub beat: f64,
    /// The pattern that is played alone, and the place in it.
    pub alone: Option<(Id, f64)>,
    pub recording: Option<Recording>,
    /// Name of the sound output, or why there is none.
    pub device: String,
    /// Samples per second.
    pub rate: u32,
    /// Part of the available time used, 0 to 1.
    pub load: f32,
    /// What could not be loaded, or has stopped working.
    pub problems: Vec<String>,
    /// Which level display belongs to which track, and which unit to which effect.
    pub meters: Vec<(Id, usize)>,
    pub units: Vec<(Id, usize)>,
    /// Frozen tracks whose kept sound is played now, so their instruments and effects are not loaded.
    pub resting: Vec<Id>,
}

#[derive(Debug, Clone)]
pub struct Recording {
    pub device: String,
    pub seconds: f64,
    /// Loudest moment lately, 0 to 1.
    pub level: f32,
    pub with_song: bool,
}

/// A finished recording. With a song: the beat it was asked to start at, and the second of the song at which the sound really begins.
type Taken = (Sample, Option<(f64, f64)>);

struct Take {
    recorder: Recorder,
    from: Option<f64>,
    first: Option<f64>,
}

enum Message {
    Record(Option<String>, Option<f64>, mpsc::Sender<Result<String>>),
    RecordEnd(mpsc::Sender<Result<Taken>>),
    Play(Option<f64>),
    /// Repeats one pattern alone, on a track.
    Pattern(Id, Option<Id>, f64),
    Stop,
    Seek(f64),
    Key(Id, u8, Option<f32>),
    Reopen(Id),
    /// Loads the instrument and effects of a frozen track, for a while.
    Wake(Id),
    /// Kept sounds have changed.
    LookAgain,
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
    pub(crate) fn start(song: Arc<Song>, shelf: Arc<Shelf>, kept: Arc<Kept>) -> Arc<Self> {
        let (send, inbox) = mpsc::channel();
        let live = Arc::new(Self { send: Mutex::new(send), plugins: Plugins::default(), status: Arc::default(), shared: Arc::default() });
        let (plugins, status, shared) = (live.plugins.clone(), live.status.clone(), live.shared.clone());
        std::thread::spawn(move || run(&song, &inbox, &plugins, &status, &shared, &shelf, &kept));
        live
    }

    fn tell(&self, m: Message) {
        let _ = lock(&self.send).send(m);
    }
    /// From a beat, or from where it stands.
    pub fn play(&self, from: Option<f64>) {
        self.tell(Message::Play(from));
    }
    /// Repeats a pattern alone, from a beat inside it. Without a track, the one it is placed on plays it.
    pub fn play_pattern(&self, pattern: Id, track: Option<Id>, from: f64) {
        self.tell(Message::Pattern(pattern, track, from));
    }
    pub fn stop(&self) {
        self.tell(Message::Stop);
    }
    pub fn seek(&self, beat: f64) {
        self.tell(Message::Seek(beat));
    }
    /// Presses a key on a track's instrument, or lets go of it when `velocity` is `None`.
    pub fn key(&self, track: Id, pitch: u8, velocity: Option<f32>) {
        self.tell(Message::Key(track, pitch, velocity));
    }
    /// Starts a crashed plugin again.
    pub fn reopen(&self, owner: Id) {
        self.tell(Message::Reopen(owner));
    }
    /// Loads what belongs to a frozen track again, for a while: to change it, or to play it by hand.
    pub fn wake(&self, owner: Id) {
        self.tell(Message::Wake(owner));
    }
    pub(crate) fn look_again(&self) {
        self.tell(Message::LookAgain);
    }
    /// Waits until the newest version of the song is loaded. Returns what went wrong.
    pub fn ready(&self) -> Vec<String> {
        let (send, answer) = mpsc::channel();
        self.tell(Message::Ready(send));
        answer.recv_timeout(Duration::from_secs(120)).unwrap_or_else(|_| vec!["The song is still loading".into()])
    }
    pub(crate) fn record(&self, input: Option<String>, from: Option<f64>) -> Result<String> {
        let (send, answer) = mpsc::channel();
        self.tell(Message::Record(input, from, send));
        answer.recv_timeout(Duration::from_secs(30)).map_err(|_| Error("The recording could not be started: there is no sound output".into()))?
    }
    pub(crate) fn record_end(&self) -> Result<Taken> {
        let (send, answer) = mpsc::channel();
        self.tell(Message::RecordEnd(send));
        answer.recv_timeout(Duration::from_secs(30)).map_err(|_| Error("The recording could not be ended".into()))?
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

#[derive(Debug, Clone, Copy)]
struct Alone {
    pattern: Id,
    track: Id,
    /// Where the song stood before.
    back: f64,
}

/// The track that plays a pattern: the wished one, the one it is placed on, or any with an instrument.
fn player_of(p: &Project, pattern: Id, wish: Option<Id>) -> Option<Id> {
    p.pattern(pattern).ok()?;
    let plays = |t: &Id| p.track(*t).is_ok_and(|t| t.instrument().is_some());
    wish.filter(plays).or_else(|| p.clips.iter().find(|c| c.pattern() == Some(pattern)).map(|c| c.track)).or_else(|| p.rows().map(|t| t.id).find(plays))
}

/// The song as it is when only one pattern plays, again and again.
fn alone(p: &Project, only: Alone) -> Option<Project> {
    let length = p.pattern(only.pattern).ok()?.length;
    let mut p = p.clone();
    p.tempo = vec![TempoPoint { beat: 0.0, bpm: p.bpm() }];
    (p.clips, p.automation) = (vec![], vec![]);
    for t in &mut p.tracks {
        t.solo = false;
        t.mute &= t.id != only.track;
    }
    p.add_clip(only.track, 0.0, length, Content::Pattern { pattern: only.pattern }).ok()?;
    p.loop_range = Some((0.0, length));
    Some(p)
}

fn run(song: &Song, inbox: &mpsc::Receiver<Message>, plugins: &Plugins, status: &Mutex<Status>, shared: &Mutex<Option<Arc<Shared>>>, shelf: &Shelf, kept: &Kept) {
    let mut beat = 0.0;
    loop {
        let wanted = shelf.sound();
        match Player::open(Box::new(plugins.clone()), &wanted) {
            Ok(player) => {
                *lock(shared) = Some(player.shared.clone());
                {
                    let mut s = lock(status);
                    (s.device, s.rate) = (player.device.clone(), player.rate);
                }
                // Ends when another sound output is chosen, or for good.
                match play(song, inbox, plugins, status, player, beat, kept, || shelf.sound() != wanted) {
                    Some(b) => beat = b,
                    None => break,
                }
                collect(song, plugins, &Author::User);
                plugins.clear();
            }
            Err(e) => {
                // Without a sound output the song can still be edited and exported.
                lock(status).device = e.0.clone();
                while shelf.sound() == wanted {
                    match inbox.recv_timeout(Duration::from_millis(200)) {
                        Ok(Message::Ready(answer)) => drop(answer.send(vec![e.0.clone()])),
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        _ => {}
                    }
                }
            }
        }
    }
    plugins.clear();
}

/// Follows the song until it is closed, or until `leave`. Then returns the place it stands at.
fn play(song: &Song, inbox: &mpsc::Receiver<Message>, plugins: &Plugins, status: &Mutex<Status>, mut player: Player, beat: f64, kept: &Kept, leave: impl Fn() -> bool) -> Option<f64> {
    player.seek(song.lock().project(), beat);
    let mut take: Option<Take> = None;
    let (mut seen, mut waiting, mut looked) = (0, vec![], Instant::now());
    let mut again = false;
    // Frozen tracks that are loaded all the same, and until when.
    let mut awake: HashMap<Id, Instant> = HashMap::new();
    // The pattern played alone, if any.
    let mut only: Option<Alone> = None;
    loop {
        let first = match inbox.recv_timeout(Duration::from_millis(20)) {
            Ok(m) => Some(m),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => return None,
        };
        let messages: Vec<Message> = first.into_iter().chain(inbox.try_iter()).collect();
        let (revision, project) = {
            let s = song.lock();
            (s.revision(), s.project().clone())
        };
        if take.is_none() && messages.is_empty() && leave() {
            return Some(only.map_or_else(|| player.beat(&project), |o| o.back));
        }
        let mut messages = messages.into_iter();
        // Everything asked for before a switch happens before it.
        loop {
        let next = messages.next();
        if let Some(Message::Reopen(owner)) = &next {
            player.builder.reopen(*owner);
            again = true;
        }
        let owner = |id: Id| project.track(id).ok().or_else(|| project.tracks.iter().find(|t| t.effects.iter().any(|e| e.id == id))).or_else(|| project.clips.iter().find(|c| c.effects().iter().any(|e| e.id == id)).and_then(|c| project.track(c.track).ok())).filter(|t| t.frozen).map(|t| t.id);
        if let Some(Message::Wake(id) | Message::Key(id, ..)) = &next && let Some(t) = owner(*id) {
            again |= awake.insert(t, Instant::now() + Duration::from_secs(60)).is_none();
        }
        again |= matches!(next, Some(Message::LookAgain));
        let was = only;
        // Only a song that runs straight on can be recorded to.
        let straight = take.as_ref().is_some_and(|t| t.from.is_some());
        match &next {
            Some(Message::Pattern(id, on, _)) if let Some(track) = player_of(&project, *id, *on) => only = Some(Alone { pattern: *id, track, back: only.map_or_else(|| player.beat(&project), |o| o.back) }),
            Some(Message::Stop | Message::Play(_) | Message::Seek(_) | Message::Record(_, Some(_), _)) => only = None,
            _ if only.is_some_and(|o| alone(&project, o).is_none()) => only = None,
            _ => {}
        }
        if was.is_some() && only.is_none() {
            player.stop();
        }
        let mut heard = only.and_then(|o| alone(&project, o)).map(Arc::new).unwrap_or(project.clone());
        if (straight || matches!(&next, Some(Message::Record(_, Some(_), _)))) && heard.loop_range.is_some() {
            Arc::make_mut(&mut heard).loop_range = None;
            again |= !straight;
        }
        if revision != seen || again || was.map(|w| (w.pattern, w.track)) != only.map(|o| (o.pattern, o.track)) {
            let resting = if heard.tracks.iter().any(|t| t.frozen) {
                let (p, list) = kept.rest(&heard, player.rate, |t| awake.contains_key(&t));
                heard = Arc::new(p);
                list
            } else { vec![] };
            player.update(&heard);
            if let (Some(w), None) = (was, only) {
                player.seek(&project, w.back);
            }
            (seen, again) = (revision, false);
            let mut s = lock(status);
            s.problems = player.builder.problems.clone();
            s.resting = resting;
            s.meters = project.tracks.iter().filter_map(|t| Some((t.id, player.builder.meter(t.id)?))).collect();
            s.units = project.effects().filter_map(|e| Some((e.id, player.builder.slot(e.id)?))).collect();
        }
        match next {
            None => break,
            Some(Message::Play(from)) => {
                if let Some(b) = from {
                    player.seek(&project, b);
                }
                player.play();
            }
            Some(Message::Pattern(_, _, from)) => {
                if only.is_some() {
                    player.seek(&heard, from);
                    player.play();
                }
            }
            Some(Message::Stop) => player.stop(),
            Some(Message::Seek(b)) => player.seek(&project, b),
            Some(Message::Key(channel, pitch, velocity)) => player.key(channel, pitch, velocity),
            Some(Message::Ready(answer)) => waiting.push(answer),
            Some(Message::Reopen(_) | Message::Wake(_) | Message::LookAgain) => {}
            Some(Message::Record(input, from, answer)) => {
                let _ = answer.send(if take.is_some() { fail("A recording is running already") } else {
                    Recorder::start(input.as_deref()).map(|recorder| {
                        if let Some(b) = from {
                            player.seek(&project, b);
                            player.play();
                        }
                        let device = recorder.device.clone();
                        take = Some(Take { recorder, from, first: None });
                        device
                    })
                });
            }
            Some(Message::RecordEnd(answer)) => {
                let _ = answer.send(match take.take() {
                    None => fail("Nothing is being recorded"),
                    Some(t) => {
                        if t.from.is_some() {
                            player.stop();
                            // The loop comes back.
                            again = true;
                        }
                        let first = t.first;
                        let from = t.from;
                        t.recorder.finish().and_then(|s| match (from, first) {
                            (Some(b), Some(f)) => Ok((s, Some((b, f)))),
                            (Some(_), None) => fail("The recording was too short to be placed"),
                            _ => Ok((s, None)),
                        })
                    }
                });
            }
        }
        }
        {
            let mut s = lock(status);
            if let Some(t) = &mut take {
                // Known once the song has really begun to sound.
                if let (Some(b), None, Some(began), true) = (t.from, t.first, t.recorder.began(), player.is_playing())
                    && player.beat(&project) > b {
                        t.first = Some(player.second_at(began));
                    }
            }
            s.recording = take.as_ref().map(|t| Recording { device: t.recorder.device.clone(), seconds: t.recorder.seconds(), level: s.recording.as_ref().map_or(0.0, |r| r.level * 0.85).max(t.recorder.level()), with_song: t.from.is_some() });
            s.playing = player.is_playing();
            match only.and_then(|o| Some((o, alone(&project, o)?))) {
                Some((o, p)) => (s.beat, s.alone) = (o.back, Some((o.pattern, player.beat(&p)))),
                None => (s.beat, s.alone) = (player.beat(&project), None),
            }
            s.load = player.shared.load.load(Relaxed) as f32 / 1000.0;
            waiting.drain(..).for_each(|a: mpsc::Sender<Vec<String>>| drop(a.send(s.problems.clone())));
        }
        if looked.elapsed() > Duration::from_millis(700) {
            looked = Instant::now();
            collect(song, plugins, &Author::User);
            let n = awake.len();
            awake.retain(|t, until| {
                let open = |id: Id| plugins.get(id).is_some_and(|r| r.window_open());
                *until > looked || open(*t) || project.track(*t).is_ok_and(|t| t.effects.iter().any(|e| open(e.id)))
            });
            again |= awake.len() != n;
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
}
