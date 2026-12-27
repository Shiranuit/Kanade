//! One song's sound. A thread of its own follows every change to the song.

use std::collections::HashMap;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use kanade_core::{Author, Content, Error, Id, Project, Result, Song, TempoPoint, fail, file};
use kanade_engine::sample::Loading;
use kanade_engine::{Change, Cue, Player, Recorder, Sample, Shared, Stage};
use kanade_plugins::Plugins;

use crate::kept::Kept;
use crate::settings::Shelf;
use crate::turns::{Track, Turns};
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
    /// What the nodes of each patch give, by track or effect.
    pub scopes: Vec<(Id, Arc<kanade_engine::scope::Scope>)>,
    /// Tracks whose kept sound is played now, so their instruments and effects need nothing.
    pub resting: Vec<Id>,
    /// Tracks that somebody works on, so that they play themselves.
    pub awake: Vec<Id>,
    /// The song has needed much of the computer.
    pub heavy: bool,
    /// How many recordings are ready, and how many the song still waits for in all. It begins to play after that.
    pub loading: Option<(usize, usize)>,
    /// The scene that is on, or comes next.
    pub scene: Option<Id>,
    /// The run of scenes that plays, and how many beats of it are over.
    pub run: Option<(Id, f64)>,
    /// The order of sections that plays, and how many beats of it are over.
    pub order: Option<(Id, f64)>,
    /// The version that is heard in place of the song. 0 is the song itself, made as loud as another.
    pub other: Option<Id>,
}

/// Another version to hear in place of the song.
#[derive(Debug, Clone)]
pub struct Heard {
    pub id: Id,
    pub song: Arc<Project>,
    /// The song it was made from, when it is that song with some changes: then it goes along with whatever is done to it.
    pub base: Option<Arc<Project>>,
}

/// The number under which the song with changes on trial is heard.
pub const TRIAL: Id = Id::MAX;

/// Whose settings must not be brought into the song, because something else is heard.
#[derive(Default)]
enum Away {
    #[default]
    Nobody,
    All,
    /// These differ on trial.
    Some(Vec<Id>),
}

/// What becomes of plugins that play something other than the song.
#[derive(Default)]
struct Apart {
    who: Mutex<Away>,
    /// What was set inside those that only play on trial, with their names, until somebody takes it.
    set: Mutex<Vec<(Id, String, Arc<kanade_core::PluginBlob>)>>,
}

impl Away {
    fn of(h: Option<&Heard>) -> Self {
        let Some(h) = h else { return Self::Nobody };
        let Some(base) = &h.base else { return Self::All };
        let tracks = h.song.tracks.iter().filter(|t| base.track(t.id).map(|b| &b.source).ok() != Some(&t.source)).map(|t| t.id);
        Self::Some(tracks.chain(h.song.effects().filter(|e| !base.effects().any(|b| b.id == e.id && b.kind == e.kind)).map(|e| e.id)).collect())
    }
    fn has(&self, owner: Id) -> bool {
        match self { Self::Nobody => false, Self::All => true, Self::Some(l) => l.contains(&owner) }
    }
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

/// When to go to another scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Now,
    NextBar,
    /// The next marker, or where the loop starts again.
    NextSection,
    /// The next place at which the music may be left.
    NextExit,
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
    /// Somebody looks at a track and may change it soon.
    Look(Id),
    /// Kept sounds have changed.
    LookAgain,
    /// Goes to a scene, or back to the layers as they are.
    Scene(Option<Id>, When, f64),
    Run(Id),
    Order(Id),
    Hear(Option<Heard>),
    /// Answers once the newest version of the song is playing.
    Ready(mpsc::Sender<Vec<String>>),
}

pub struct Live {
    send: Mutex<mpsc::Sender<Message>>,
    pub plugins: Plugins,
    status: Arc<Mutex<Status>>,
    shared: Arc<Mutex<Option<Arc<Shared>>>>,
    away: Arc<Apart>,
    loading: Arc<Mutex<Arc<Loading>>>,
}

impl Live {
    pub(crate) fn start(song: Arc<Song>, shelf: Arc<Shelf>, kept: Arc<Kept>) -> Arc<Self> {
        let (send, inbox) = mpsc::channel();
        let live = Arc::new(Self { send: Mutex::new(send), plugins: Plugins::default(), status: Arc::default(), shared: Arc::default(), away: Arc::default(), loading: Arc::default() });
        let (plugins, status, shared, away) = (live.plugins.clone(), live.status.clone(), live.shared.clone(), live.away.clone());
        let loading = live.loading.clone();
        std::thread::spawn(move || run(&song, &inbox, &plugins, &status, &shared, &shelf, &kept, &away, &loading));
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
    /// Says that a track is being looked at, again every few seconds. It then plays itself, so that changes are heard at
    /// once. One that is frozen stays so.
    pub fn look(&self, track: Id) {
        self.tell(Message::Look(track));
    }
    /// Goes to a scene, with a fade in beats. `None` goes back to the layers as they are.
    pub fn scene(&self, scene: Option<Id>, when: When, fade: f64) {
        self.tell(Message::Scene(scene, when, fade));
    }
    /// Plays a run of scenes from its beginning.
    pub fn run(&self, run: Id) {
        self.tell(Message::Run(run));
    }
    /// Plays the sections in another order, from the beginning.
    pub fn order(&self, order: Id) {
        self.tell(Message::Order(order));
    }
    /// Goes on with another version at the same place, or with the song itself.
    pub fn hear(&self, other: Option<Heard>) {
        *lock(&self.away.who) = Away::of(other.as_ref());
        self.tell(Message::Hear(other));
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
        let mut s = lock(&self.status).clone();
        let l = lock(&self.loading);
        s.loading = Some((l.done.load(Relaxed), l.all.load(Relaxed))).filter(|l| l.1 > 0);
        s
    }
    pub fn shared(&self) -> Option<Arc<Shared>> {
        lock(&self.shared).clone()
    }

    /// Brings settings changed inside plugins into the song.
    pub(crate) fn collect(&self, song: &Song, author: &Author) {
        collect(song, &self.plugins, author, &self.away);
    }
    /// What was set inside plugins that only play on trial, with their names. Each is given once.
    pub(crate) fn set_on_trial(&self) -> Vec<(Id, String, Arc<kanade_core::PluginBlob>)> {
        std::mem::take(&mut *lock(&self.away.set))
    }
}

fn collect(song: &Song, plugins: &Plugins, author: &Author, away: &Apart) {
    for (owner, remote) in plugins.all() {
        let (gone, trial) = { let w = lock(&away.who); (w.has(owner), matches!(*w, Away::Some(_))) };
        if gone && !trial { continue }
        if let Ok(Some(state)) = remote.changed_state() {
            if gone {
                let mut l = lock(&away.set);
                l.retain(|x| x.0 != owner);
                l.push((owner, remote.name.clone(), state));
                continue;
            }
            let mut session = song.lock();
            let label = format!("Change the sound of {}", remote.name);
            let _ = session.drag(author.clone(), &format!("plugin {owner}"), &label, |p| {
                file::set_plugin_state(p, owner, state);
                Ok(())
            });
        }
    }
}

/// Something that plays in place of the song.
#[derive(Debug, Clone, Copy, PartialEq)]
enum What {
    Pattern { pattern: Id, track: Id },
    Order(Id),
    /// Another version of the song.
    Other(Id),
}

#[derive(Debug, Clone, Copy)]
struct Alone {
    what: What,
    /// Where the song stood before.
    back: f64,
}

/// The track that plays a pattern: the wished one, the one it is placed on, or any with an instrument.
fn player_of(p: &Project, pattern: Id, wish: Option<Id>) -> Option<Id> {
    p.pattern(pattern).ok()?;
    let plays = |t: &Id| p.track(*t).is_ok_and(|t| t.instrument().is_some());
    wish.filter(plays).or_else(|| p.clips.iter().find(|c| c.pattern() == Some(pattern)).map(|c| c.track)).or_else(|| p.rows().map(|t| t.id).find(plays))
}

/// The song as it is when only one pattern plays, again and again, or in another order.
fn alone(p: &Project, what: What) -> Option<Project> {
    let (pattern, track) = match what {
        What::Pattern { pattern, track } => (pattern, track),
        What::Order(id) => return Some(p.with_order(id).ok()?.0),
        What::Other(_) => return None,
    };
    let length = p.pattern(pattern).ok()?.length;
    let mut p = p.clone();
    p.tempo = vec![TempoPoint { beat: 0.0, bpm: p.bpm() }];
    (p.clips, p.automation) = (vec![], vec![]);
    p.layers.iter_mut().for_each(|l| (l.mute, l.solo) = (false, false));
    for t in &mut p.tracks {
        t.solo = false;
        t.mute &= t.id != track;
    }
    p.add_clip(track, 0.0, length, Content::Pattern { pattern }).ok()?;
    p.loop_range = Some((0.0, length));
    Some(p)
}

/// Share of the time for sound beyond which a song counts as large.
const HEAVY: f32 = 0.3;

/// Scenes that decide about the layers at the moment.
#[derive(Debug, Clone, PartialEq)]
struct Staged {
    scene: Id,
    run: Option<Id>,
    /// What was last sent, to notice changes.
    gains: Vec<(Id, f32)>,
}

/// The sample at which a change is to come.
fn cue(p: &Project, when: When, beat: f64, playing: bool, rate: u32) -> Cue {
    let bar = p.beats_per_bar as f64;
    let ahead = beat + 0.03;
    let turn = p.loop_range.filter(|l| beat < l.1).map(|l| l.1);
    let at = match when {
        _ if !playing => return Cue::Now,
        When::Now => return Cue::Now,
        When::NextBar => Some((ahead / bar).ceil() * bar),
        When::NextExit => p.exits.iter().copied().filter(|b| *b > ahead).min_by(f64::total_cmp),
        When::NextSection => p.markers.iter().map(|m| m.beat).filter(|b| *b > ahead).min_by(f64::total_cmp).or(Some((ahead / bar).ceil() * bar).filter(|_| turn.is_none())),
    };
    let at = [at, turn].into_iter().flatten().min_by(f64::total_cmp).unwrap_or(ahead);
    Cue::At((p.clock().seconds(at) * rate as f64).round() as i64)
}

/// Everything a run of scenes does, from its beginning.
fn staging(p: &Project, run: Id, rate: u32) -> Option<Stage> {
    let r = p.run(run).ok()?;
    let clock = p.clock();
    let (a, b) = p.body();
    let (round, whole) = (clock.seconds(b) - clock.seconds(a), b - a);
    // Seconds of playing after some beats of the run, over as many repeats as that takes.
    let after = |x: f64| (x / whole).floor() * round + clock.seconds(a + x % whole) - clock.seconds(a);
    let samples = |x: f64, y: f64| ((after(y) - after(x)) * rate as f64).round() as i64;
    let first = r.passages.first()?;
    let (mut changes, mut at, mut last) = (vec![], 0.0, 0.0);
    for x in &r.passages {
        changes.push(Change { cue: if at == 0.0 { Cue::Now } else { Cue::After(samples(last, at)) }, fade: samples(at, at + if at == 0.0 { 0.0 } else { x.fade }), levels: p.scene_gains(x.scene).ok()? });
        (last, at) = (at, at + x.beats);
    }
    Some(Stage::new(p.scene_gains(first.scene).ok()?, changes, Some(samples(last, at))))
}

fn run(song: &Song, inbox: &mpsc::Receiver<Message>, plugins: &Plugins, status: &Mutex<Status>, shared: &Mutex<Option<Arc<Shared>>>, shelf: &Shelf, kept: &Kept, away: &Apart, loading: &Mutex<Arc<Loading>>) {
    let mut beat = 0.0;
    // It is still heard after the sound output was changed.
    let mut other: Option<Heard> = None;
    loop {
        let wanted = shelf.sound();
        match Player::open(Box::new(plugins.clone()), &wanted) {
            Ok(player) => {
                *lock(shared) = Some(player.shared.clone());
                *lock(loading) = player.builder.library.loading.clone();
                {
                    let mut s = lock(status);
                    (s.device, s.rate) = (player.device.clone(), player.rate);
                }
                // Ends when another sound output is chosen, or for good.
                match play(song, inbox, plugins, status, player, beat, kept, shelf, away, &mut other, || shelf.sound() != wanted) {
                    Some(b) => beat = b,
                    None => break,
                }
                collect(song, plugins, &Author::User, away);
                plugins.clear();
            }
            Err(e) => {
                // Without a sound output the song can still be edited and exported.
                lock(status).device = e.0.clone();
                while shelf.sound() == wanted {
                    match inbox.recv_timeout(Duration::from_millis(200)) {
                        Ok(Message::Ready(answer)) => drop(answer.send(vec![e.0.clone()])),
                        Ok(Message::Hear(x)) => other = x,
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
fn play(song: &Song, inbox: &mpsc::Receiver<Message>, plugins: &Plugins, status: &Mutex<Status>, mut player: Player, beat: f64, kept: &Kept, shelf: &Shelf, away: &Apart, other: &mut Option<Heard>, leave: impl Fn() -> bool) -> Option<f64> {
    player.seek(song.lock().project(), beat);
    let mut take: Option<Take> = None;
    let (mut seen, mut waiting, mut looked) = (0, vec![], Instant::now());
    let mut again = false;
    // Tracks that play themselves even though their sound is kept: until when, and whether that is needed at once.
    let mut awake: HashMap<Id, (Instant, bool)> = HashMap::new();
    let mut turns = Turns::default();
    let mut heavy = false;
    let mut settings = shelf.changes();
    let mut packs = kanade_engine::packs::changes();
    // The pattern played alone, if any.
    let mut only: Option<Alone> = None;
    // The song made for it, for one version of the song.
    let mut made: Option<(u64, What, Option<Arc<Project>>)> = None;
    let mut staged: Option<Staged> = None;
    let mut on_stage = false;
    let mut began = Instant::now();
    loop {
        let first = match inbox.recv_timeout(Duration::from_millis(20)) {
            Ok(m) => Some(m),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => return None,
        };
        let mut messages: Vec<Message> = first.into_iter().chain(inbox.try_iter()).collect();
        // While something on trial is dragged, only the newest state of it matters.
        let mut later = false;
        messages.reverse();
        messages.retain(|m| { let trial = matches!(m, Message::Hear(Some(h)) if h.id == TRIAL); let old = trial && later; later = trial; !old });
        messages.reverse();
        let (revision, project) = {
            let s = song.lock();
            (s.revision(), s.project().clone())
        };
        if take.is_none() && messages.is_empty() && leave() {
            return Some(match only { Some(Alone { what: What::Other(_), .. }) => player.beat(made.as_ref().and_then(|m| m.2.as_ref()).unwrap_or(&project)), Some(o) => o.back, None => player.beat(&project) });
        }
        let mut messages = messages.into_iter();
        // Everything asked for before a switch happens before it.
        loop {
        let next = messages.next();
        if let Some(Message::Reopen(owner)) = &next {
            player.builder.reopen(*owner);
            again = true;
        }
        // What is on trial has tracks of its own.
        let known = other.as_ref().filter(|h| h.base.is_some()).map_or(project.clone(), |h| h.song.clone());
        let owner = |id: Id| known.track(id).ok().or_else(|| known.tracks.iter().find(|t| t.effects.iter().any(|e| e.id == id))).or_else(|| known.clips.iter().find(|c| c.effects().iter().any(|e| e.id == id)).and_then(|c| known.track(c.track).ok())).map(|t| (t.id, t.frozen));
        if let Some(Message::Wake(id) | Message::Key(id, ..)) = &next && let Some((t, _)) = owner(*id) {
            let quick = matches!(next, Some(Message::Key(..)));
            let old = awake.insert(t, (Instant::now() + Duration::from_secs(60), quick));
            again |= old.is_none_or(|o| quick && !o.1);
        }
        if let Some(Message::Look(id)) = &next && let Some((t, false)) = owner(*id) {
            let until = Instant::now() + Duration::from_secs(12);
            match awake.get_mut(&t) { Some(a) => a.0 = a.0.max(until), None => { awake.insert(t, (until, false)); again = true; } }
        }
        if std::mem::replace(&mut settings, shelf.changes()) != settings { again = true }
        // Instruments have come or gone: those who play them look again.
        let now = kanade_engine::packs::changes();
        if std::mem::replace(&mut packs, now) != now {
            for (t, x) in kanade_core::file::patches(&project) { if x.parts.iter().any(|q| q.kind.set().is_some()) { player.builder.reopen(t) } }
            again = true;
        }
        again |= turns.pass(player.is_playing(), Instant::now());
        again |= matches!(next, Some(Message::LookAgain));
        let was = only;
        let mut turn: Option<f64> = None;
        // Only a song that runs straight on can be recorded to.
        let straight = take.as_ref().is_some_and(|t| t.from.is_some());
        // A song on trial goes along with the song.
        if let Some(h) = &mut *other && let Some(b) = &h.base && !Arc::ptr_eq(b, &project) {
            *h = Heard { id: h.id, song: Arc::new(h.song.followed(b, &project)), base: Some(project.clone()) };
            *lock(&away.who) = Away::of(Some(h));
            (made, again) = (None, true);
        }
        // What a pattern or an order is taken from.
        let mut whole = other.as_ref().filter(|h| h.base.is_some()).map_or(project.clone(), |h| h.song.clone());
        // Where the song stands, to go back to after something else.
        let here = match only { Some(o) if !matches!(o.what, What::Other(_)) => o.back, Some(_) => player.beat(made.as_ref().and_then(|m| m.2.as_ref()).unwrap_or(&project)), None => player.beat(&project) };
        match &next {
            Some(Message::Pattern(id, on, _)) if let Some(track) = player_of(&whole, *id, *on) => only = Some(Alone { what: What::Pattern { pattern: *id, track }, back: here }),
            Some(Message::Order(id)) if whole.with_order(*id).is_ok() => only = Some(Alone { what: What::Order(*id), back: here }),
            Some(Message::Hear(x)) => {
                let new = x.as_ref().map(|h| Alone { what: What::Other(h.id), back: 0.0 });
                // Where it stands goes on in the other version.
                let there = only.filter(|o| matches!(o.what, What::Other(_))).and_then(|_| made.as_ref()?.2.clone()).unwrap_or(project.clone());
                let song = x.as_ref().map_or(project.clone(), |h| h.song.clone());
                if there.tempo != song.tempo && !only.is_some_and(|o| !matches!(o.what, What::Other(_))) { turn = Some(player.beat(&there)) }
                // A pattern goes on by itself while changes are switched on and off.
                let goes_on = only.is_some_and(|o| !matches!(o.what, What::Other(_))) && x.as_ref().is_none_or(|h| h.base.is_some());
                if !goes_on && (new.is_some() || only.is_some()) { only = new }
                whole = x.as_ref().filter(|h| h.base.is_some()).map_or(project.clone(), |h| h.song.clone());
                (*other, made) = (x.clone(), None);
                again = true;
            }
            Some(Message::Stop | Message::Play(_) | Message::Seek(_)) if only.is_some_and(|o| matches!(o.what, What::Other(_))) => {}
            Some(Message::Stop | Message::Play(_) | Message::Seek(_) | Message::Record(_, Some(_), _)) => only = None,
            None if only.is_some_and(|o| matches!(o.what, What::Order(_))) && began.elapsed() > Duration::from_millis(500) && !player.is_playing() => only = None,
            _ => {}
        }
        // Another version is over as soon as something else is heard.
        if other.as_ref().is_some_and(|h| h.base.is_none()) && !only.is_some_and(|o| matches!(o.what, What::Other(_))) { *other = None; *lock(&away.who) = Away::Nobody }
        // It comes back once a pattern, or another order, has been heard.
        if only.is_none() && !straight && !matches!(next, Some(Message::Record(..))) && let Some(h) = other.as_ref().filter(|h| h.base.is_some()) { only = Some(Alone { what: What::Other(h.id), back: 0.0 }) }
        let trial = |o: Option<Alone>| o.is_some_and(|o| o.what == What::Other(TRIAL));
        if let Some(o) = only {
            if made.as_ref().is_none_or(|m| (m.0, m.1) != (revision, o.what)) { made = Some((revision, o.what, if let What::Other(_) = o.what { other.as_ref().map(|h| h.song.clone()) } else { alone(&whole, o.what).map(Arc::new) })) }
            if made.as_ref().is_some_and(|m| m.2.is_none()) { only = None }
        }
        let apart = |o: Option<Alone>| o.filter(|o| !matches!(o.what, What::Other(_)));
        if apart(was).is_some() && apart(only).is_none() {
            player.stop();
        }
        // What becomes of the scenes: `None` leaves them, `Some(None)` ends them.
        let mut stage: Option<Option<Stage>> = None;
        let present = |p: &Project| { let g = p.present_levels(); p.layers.iter().zip(g).map(|(l, x)| (l.id, if x.on { kanade_engine::gain(x.gain_db) } else { 0.0 })).collect::<Vec<_>>() };
        match &next {
            Some(Message::Scene(Some(id), when, fade)) if let Ok(gains) = project.scene_gains(*id) => {
                let now = player.beat(&project);
                let clock = project.clock();
                let fade = ((clock.seconds(now + fade.max(0.0)) - clock.seconds(now)) * player.rate as f64) as i64;
                let change = Change { cue: cue(&project, *when, now, player.is_playing(), player.rate), fade, levels: gains.clone() };
                stage = Some(Some(Stage::new(present(&project), vec![change], None)));
                staged = Some(Staged { scene: *id, run: None, gains });
            }
            Some(Message::Run(id)) if let Some(s) = staging(&project, *id, player.rate) => {
                if !trial(only) { only = None }
                stage = Some(Some(s));
                staged = Some(Staged { scene: project.run(*id).map_or(0, |r| r.passages[0].scene), run: Some(*id), gains: vec![] });
            }
            Some(Message::Scene(None, ..)) => staged = None,
            // A run ends when something else is asked for.
            Some(Message::Stop | Message::Play(Some(_)) | Message::Seek(_) | Message::Pattern(..) | Message::Order(_) | Message::Record(..)) if staged.as_ref().is_some_and(|x| x.run.is_some()) => { player.stop(); staged = None }
            None if staged.as_ref().is_some_and(|x| x.run.is_some()) && began.elapsed() > Duration::from_millis(500) && !player.is_playing() => staged = None,
            _ => {}
        }
        if let Some(x) = &mut staged && x.run.is_none() && stage.is_none() {
            match project.scene_gains(x.scene) {
                // The scene was changed while it is on.
                Ok(g) if g != x.gains => {
                    x.gains = g.clone();
                    stage = Some(Some(Stage::new(present(&project), vec![Change { cue: Cue::Now, fade: 0, levels: g }], None)));
                }
                Ok(_) => {}
                Err(_) => staged = None,
            }
        }
        if staged.is_none() && on_stage { stage = Some(None) }
        on_stage = staged.is_some();
        let mut heard = only.and_then(|_| made.as_ref()?.2.clone()).unwrap_or(project.clone());
        if (straight || matches!(&next, Some(Message::Record(_, Some(_), _)))) && heard.loop_range.is_some() {
            Arc::make_mut(&mut heard).loop_range = None;
            again |= !straight;
        }
        if revision != seen || again || stage.is_some() || was.map(|w| w.what) != only.map(|o| o.what) {
            // What only plays for the moment must not be taken for the song.
            let cache = shelf.get().cache != crate::settings::When::Never;
            let of = |t: Id| if only.is_some() && !(trial(only) && crate::kept::same(&project, &heard, t)) { song.id | 1 << 31 } else { song.id };
            // In a loop, a track only goes to rest once the loop has a sound of its own, or notes at its end would be cut off.
            let tracks = heard.rows().map(|t| Track { id: t.id, kept: kept.found(of(t.id), &heard, t.id, player.rate).filter(|k| t.frozen || cache && (k.1.is_some() || heard.loop_range.is_none() || turns.rests(t.id))), frozen: t.frozen, awake: awake.get(&t.id).map(|a| a.1) }).collect();
            turns.decide(tracks, player.is_playing(), |id| player.builder.meter(id).is_some(), Instant::now());
            heavy |= turns.by_itself();
            if staged.is_some() && (only.is_none() || trial(only)) {
                let p = Arc::make_mut(&mut heard);
                if staged.as_ref().is_some_and(|x| x.run.is_some()) { p.loop_range = Some(project.body()) }
                p.layers_open();
            }
            // Alone, a pattern is heard whatever the scene says.
            if only.is_some() && !trial(only) { stage = Some(None); staged = None; on_stage = false; }
            player.update_with(&heard, stage, &turns.stands());
            if let (Some(w), None) = (apart(was), apart(only)) {
                player.seek(&project, w.back);
            }
            if let Some(b) = turn { player.seek(&heard, b) }
            (seen, again) = (revision, false);
            let mut s = lock(status);
            s.problems = player.builder.problems.clone();
            s.resting = turns.resting();
            s.meters = heard.tracks.iter().filter_map(|t| Some((t.id, player.builder.meter(t.id)?))).collect();
            s.scopes = player.builder.scopes.iter().map(|(k, v)| (*k, v.clone())).collect();
            s.units = heard.effects().filter_map(|e| Some((e.id, player.builder.slot(e.id)?))).collect();
        }
        match next {
            None => break,
            Some(Message::Play(from)) => {
                if let Some(b) = from {
                    player.seek(&heard, b);
                }
                player.play();
            }
            Some(Message::Order(_)) => {
                if only.is_some() {
                    player.seek(&heard, 0.0);
                    player.play();
                    began = Instant::now();
                }
            }
            Some(Message::Pattern(_, _, from)) => {
                if only.is_some() {
                    player.seek(&heard, from);
                    player.play();
                }
            }
            Some(Message::Stop) => player.stop(),
            Some(Message::Seek(b)) => player.seek(&heard, b),
            Some(Message::Key(channel, pitch, velocity)) => player.key(channel, pitch, velocity),
            Some(Message::Ready(answer)) => waiting.push(answer),
            Some(Message::Run(_)) => {
                if staged.is_some() {
                    player.seek(&project, project.body().0);
                    player.play();
                    began = Instant::now();
                }
            }
            Some(Message::Reopen(_) | Message::Wake(_) | Message::Look(_) | Message::LookAgain | Message::Scene(..) | Message::Hear(_)) => {}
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
            (s.alone, s.order, s.other) = (None, None, None);
            s.beat = match only.and_then(|o| Some((o, made.as_ref()?.2.clone()?))) {
                Some((Alone { what: What::Pattern { pattern, .. }, back }, p)) => { s.alone = Some((pattern, player.beat(&p))); back }
                Some((Alone { what: What::Order(id), .. }, p)) => { let at = player.beat(&p); s.order = Some((id, at)); project.order_place(id, at) }
                Some((Alone { what: What::Other(id), .. }, p)) => { s.other = Some(id); player.beat(&p) }
                None => player.beat(&project),
            };
            s.run = staged.as_ref().and_then(|x| x.run).map(|r| {
                let (a, b) = project.body();
                let clock = project.clock();
                let (t, round) = (player.shared.staged.load(Relaxed) as f64 / player.rate as f64, clock.seconds(b) - clock.seconds(a));
                (r, (t / round).floor() * (b - a) + clock.beat(clock.seconds(a) + t % round) - a)
            });
            s.scene = staged.as_ref().map(|x| match s.run {
                Some((r, at)) => project.run(r).ok().and_then(|r| { let mut end = 0.0; r.passages.iter().find(|x| { end += x.beats; at < end }).map(|x| x.scene) }).unwrap_or(x.scene),
                None => x.scene,
            });
            s.load = player.shared.load.load(Relaxed) as f32 / 1000.0;
            heavy |= s.playing && s.load > HEAVY;
            s.heavy = heavy;
            s.awake = awake.keys().copied().collect();
            waiting.drain(..).for_each(|a: mpsc::Sender<Vec<String>>| drop(a.send(s.problems.clone())));
        }
        if looked.elapsed() > Duration::from_millis(700) {
            looked = Instant::now();
            collect(song, plugins, &Author::User, away);
            let n = awake.len();
            let open = |id: Id| plugins.get(id).is_some_and(|r| r.window_open());
            // What an open window shows has to go on.
            for t in project.rows().filter(|t| open(t.id) || t.effects.iter().any(|e| open(e.id))) { awake.entry(t.id).or_insert((looked, false)).0 = looked + Duration::from_secs(5); }
            let more = awake.len() != n;
            awake.retain(|_, a| a.0 > looked);
            again |= more || awake.len() != n;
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
