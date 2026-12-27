//! The window: which songs are open, what is selected, and the bars around the work area.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use eframe::egui::{self, *};
use kanade_core::theory::{self, ChordSpan, Key, Scale};
use kanade_core::{EffectKind, Author, Clock, Content, Id, Instrument, MASTER, Note, Project, Result, Song, Side, SongId, Source, Synth, midi};
use kanade_engine::Sample;
use kanade_studio::{Live, Status, Studio, home, serve, Settings};

use crate::files::FileDialog;
use crate::look::*;
use crate::{browser, comments, dialogs, dock, embed, helper, mixer, roll, timeline};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Tab {
    Playlist,
    Roll,
    Mixer,
    Sound,
    Nodes,
    Browser,
    Helper,
    Comments,
    Layers,
    Collection,
    Ideas,
    Versions,
    Scripts,
    /// The panel of an extension.
    Extension(crate::panels::Name),
}

/// Which part of the window Delete, Ctrl+A and the like act on.
#[derive(Clone, Copy, PartialEq)]
pub enum Focus {
    Timeline,
    Roll,
    /// The nodes of a sound.
    Nodes,
}

/// How one song is being looked at.
pub struct View {
    pub left: f64,
    /// Points per beat.
    pub scale: f32,
    pub top: f32,
    pub row: f32,
    pub clips: BTreeSet<Id>,
    pub pattern: Option<Id>,
    /// The chosen track. Every part of the window shows this one.
    pub track: Id,
    /// A track that went, with its pattern, and the one shown in its place: when it comes back, it is chosen again.
    lost: Option<(Id, Option<Id>, Id)>,
    /// `None` shows the sends of the chosen track.
    pub effect: Option<Id>,
    /// The chosen recording, and which of its own effects is shown.
    pub piece: Option<Id>,
    pub piece_effect: Option<Id>,
    /// A stretch of time on some tracks, chosen to comment on or cut out.
    pub area: Option<(f64, f64, Vec<Id>)>,
    /// The clip under the mouse, and the beat there.
    pub under: Option<(Id, f64)>,
    pub strips_left: f32,
    pub draft: Option<comments::Draft>,
    /// The comment that is open, and the answer being written.
    pub thread: Option<Id>,
    pub answer: String,
    pub find_thread: bool,
    pub all_threads: bool,
    /// Remarks by assistants that were there already.
    heard: usize,
    /// Part of the window to bring to the front.
    pub tab: Option<Tab>,
    pub roll: roll::View,
    pub fitted: bool,
}

impl View {
    fn new(p: &Project) -> Self {
        let first = p.rows().next();
        Self { left: 0.0, scale: 12.0, top: 0.0, row: 64.0, clips: BTreeSet::new(), pattern: None, track: first.map_or(MASTER, |t| t.id), lost: None, effect: first.and_then(|t| t.effects.first()).map(|e| e.id), piece: None, piece_effect: None, area: None, under: None, strips_left: 0.0, draft: None, thread: None, answer: String::new(), find_thread: false, all_threads: false, heard: heard(p), tab: None, roll: Default::default(), fitted: false }
    }
}

fn heard(p: &Project) -> usize {
    p.comments.iter().flat_map(|c| &c.thread).filter(|r| r.agent.is_some()).count()
}

/// The shown song as it is in this frame.
#[derive(Clone)]
pub struct Shown {
    pub id: SongId,
    pub song: Arc<Song>,
    pub p: Arc<Project>,
    pub live: Arc<Live>,
    pub status: Status,
    pub clock: Clock,
    pub chords: Arc<Vec<ChordSpan>>,
    /// Every note as it is heard, with its track.
    pub notes: Arc<Vec<(Id, Note)>>,
    /// Set when `p` is the song as it is on trial: changes go into this idea, and `song` is that idea.
    pub idea: Option<SongId>,
}

impl Shown {
    /// The song to ask about what is seen here.
    pub fn place(&self) -> SongId {
        self.idea.unwrap_or(self.id)
    }
}

/// What can be dragged from one part of the window to another.
#[derive(Clone)]
pub enum Gift {
    Sound(PathBuf),
    New(String, Instrument),
    /// A folder of recorded notes.
    Folder(PathBuf),
    Effect(String, EffectKind),
}

impl Gift {
    pub fn name(&self) -> String {
        match self {
            Self::Sound(f) | Self::Folder(f) => f.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            Self::New(n, _) | Self::Effect(n, _) => n.clone(),
        }
    }
}

/// What is worked out from a version of a song and kept until the next.
type Known = (u64, Arc<Vec<ChordSpan>>, Arc<Vec<(Id, Note)>>);
type Done = Box<dyn FnOnce(&mut App) + Send>;
type Waves = Arc<Mutex<HashMap<PathBuf, Option<Arc<Vec<(f32, f32)>>>>>>;

#[derive(Clone, Copy, Default)]
pub struct Level {
    pub now: [f32; 2],
    pub hold: [f32; 2],
}

pub struct App {
    pub studio: Arc<Studio>,
    pub agents: Option<Arc<serve::Agents>>,
    pub settings: Settings,
    pub now: Option<SongId>,
    pub views: HashMap<SongId, View>,
    pub ctx: Context,
    pub focus: Focus,
    known: u64,
    pub layout: dock::Layout,
    /// Where each visible part was drawn last.
    pub places: HashMap<Tab, Rect>,
    /// Whether a mouse button is down in any window.
    held: bool,
    /// The window in which a mouse button has just gone down.
    fresh_press: Option<ViewportId>,
    /// The plugin whose interface belongs in this picture, if any.
    pub embedded: Option<embed::Target>,
    placed: embed::Placed,
    pub helper: helper::Helper,
    pub browser: browser::Browser,
    pub dialogs: dialogs::Dialogs,
    pub panels: crate::panels::Panels,
    pub levels: HashMap<Id, Level>,
    pub timeline_drag: timeline::Drag,
    pub spectrum: mixer::Spectrum,
    pub preview: Option<Preview>,
    waves: Waves,
    wave_jobs: mpsc::Sender<PathBuf>,
    chords: HashMap<SongId, Known>,
    gesture: Option<(SongId, Instant)>,
    /// How often a mouse button went down. Each press begins a new step in the history.
    presses: u64,
    send: mpsc::Sender<Done>,
    done: mpsc::Receiver<Done>,
    pub busy: Vec<(u64, String)>,
    pub going: crate::layers::Going,
    pub orders: crate::sections::Orders,
    pub shelf: crate::collection::Shelf,
    pub versions: crate::versions::Versions,
    pub ideas: crate::ideas::Ideas,
    pub scripts: crate::scripts::Scripts,
    pub nodes: crate::nodes::Nodes,
    pub origins: crate::origins::Origins,
    pub beside: crate::beside::Beside,
    pub ear: crate::ear::Ear,
    pub weigh: crate::weigh::Weigh,
    pub scenes: crate::weigh::Scenes,
    jobs: u64,
    toasts: Vec<(String, bool, Instant)>,
    title: String,
    last_frame: Instant,
    shot: Option<Shot>,
    /// The track the sound engine was last told about, and when.
    looked: Option<(SongId, Id, Instant)>,
}

/// A second, tiny song that plays single recordings from the browser.
/// What a ready-made sound is called among the things to listen to.
pub fn taste_of(r: &kanade_studio::ready::Ready) -> PathBuf {
    PathBuf::from(format!("ready-made/{}/{}", r.group, r.patch.name))
}

pub struct Preview {
    song: Arc<Song>,
    pub live: Arc<Live>,
    pub path: PathBuf,
}

/// Saves a picture of the window and quits. For looking at changes to the window.
struct Shot {
    path: PathBuf,
    frames: u32,
}

pub fn run(files: Vec<PathBuf>) -> Result<()> {
    let studio = Studio::new(&home());
    let agents = serve::start(studio.clone(), serve::channel());
    let size = std::env::var("KANADE_SIZE").ok().and_then(|s| { let (w, h) = s.split_once('x')?; Some([w.parse().ok()?, h.parse().ok()?]) }).unwrap_or([1440.0, 880.0]);
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default().with_inner_size(size).with_min_inner_size([980.0, 620.0]).with_icon(icon()).with_app_id("kanade"),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native("Kanade", options, Box::new(move |cc| Ok(Box::new(App::new(&cc.egui_ctx, studio, agents, files))))).map_err(|e| kanade_core::Error(format!("The window could not be opened: {e}")))
}

fn icon() -> IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/kanade.png")).unwrap_or_default()
}

/// The mark of Kanade in the colours of the theme: a string that swings, and the sound leaving it.
fn logo(p: &Painter, r: Rect) {
    let t = th();
    plate(p, r, r.width() * 0.24, lift(t.accent, 10), lift(t.accent, -12), None);
    let at = |x: f32, y: f32| r.min + vec2(x, y) * r.width() / 464.0;
    let side = |out: f32| (0..=12).map(move |i| { let u = i as f32 / 12.0; (134.0 + out * (std::f32::consts::PI * u).sin(), 74.0 + 316.0 * u) });
    p.add(Shape::convex_polygon(side(42.0).chain(side(-42.0).collect::<Vec<_>>().into_iter().rev()).map(|(x, y)| at(x, y)).collect(), t.on_accent, Stroke::NONE));
    let s = Stroke::new(r.width() * 0.125, t.on_accent);
    p.add(Shape::line(vec![at(334.0, 102.0), at(206.0, 232.0), at(334.0, 362.0)], s));
}

impl App {
    pub fn new(ctx: &Context, studio: Arc<Studio>, agents: Result<Arc<serve::Agents>>, files: Vec<PathBuf>) -> Self {
        let settings = studio.settings.get();
        fonts(ctx);
        apply(ctx, THEMES[settings.theme.min(THEMES.len() - 1)]);
        let (send, done) = mpsc::channel();
        let (wave_jobs, inbox) = mpsc::channel::<PathBuf>();
        let waves = Waves::default();
        let (cache, paint) = (waves.clone(), ctx.clone());
        std::thread::spawn(move || {
            for path in inbox {
                let peaks = Sample::read(&path).map(|s| s.peaks(((s.seconds() * 60.0) as usize).clamp(200, 40_000))).unwrap_or_default();
                cache.lock().unwrap_or_else(|e| e.into_inner()).insert(path, Some(Arc::new(peaks)));
                paint.request_repaint();
            }
        });
        // Redraws when an agent changes something, and otherwise lets the computer rest.
        let (watched, paint, there) = (Arc::downgrade(&studio), ctx.clone(), agents.as_ref().ok().cloned());
        std::thread::spawn(move || {
            let mut last = (0, 0, 0, vec![]);
            loop {
                std::thread::sleep(Duration::from_millis(60));
                let Some(s) = watched.upgrade() else { break };
                let songs = s.workspace.songs();
                let now = (songs.len(), songs.iter().map(|x| x.lock().revision()).sum::<u64>(), s.offers() + 1000 * s.together.waiting().len(), there.as_ref().map_or(vec![], |a| a.names()));
                if now != last {
                    last = now;
                    paint.request_repaint();
                }
            }
        });
        let mut app = Self {
            known: studio.settings.changes(),
            layout: dock::Layout::read(settings.layout.as_ref()),
            places: HashMap::new(),
            held: false,
            fresh_press: None,
            embedded: None,
            placed: Default::default(),
            helper: Default::default(),
            studio,
            agents: None,
            settings,
            now: None,
            views: HashMap::new(),
            ctx: ctx.clone(),
            focus: Focus::Timeline,
            browser: Default::default(),
            dialogs: Default::default(),
            panels: Default::default(),
            levels: HashMap::new(),
            timeline_drag: Default::default(),
            spectrum: Default::default(),
            preview: None,
            waves,
            wave_jobs,
            chords: HashMap::new(),
            gesture: None,
            presses: 0,
            send,
            done,
            busy: vec![],
            going: Default::default(),
            orders: Default::default(),
            shelf: Default::default(),
            versions: Default::default(), ideas: Default::default(),
            scripts: Default::default(),
            nodes: Default::default(),
            origins: Default::default(),
            beside: Default::default(),
            ear: Default::default(),
            weigh: Default::default(),
            scenes: Default::default(),
            jobs: 0,
            toasts: vec![],
            title: String::new(),
            last_frame: Instant::now(),
            looked: None,
            shot: std::env::var_os("KANADE_SHOT").map(|p| Shot { path: p.into(), frames: 0 }),
        };
        match agents {
            Ok(a) => app.agents = Some(a),
            Err(_) => app.toast("Another Kanade is open. Agents work in that one", true),
        }
        app.dialogs.recover = app.studio.recoverable();
        // Once, at the first start.
        if !cfg!(test) && app.shot.is_none() && !app.settings.offered && let Some(s) = kanade_studio::sources::all().first().filter(|s| s.here() == 0) { app.dialogs.offer = Some((s.name.clone(), "Kanade comes with synths, pads, drums and more. Violins, flutes or a piano sound right only as recordings, which are not included.".into())) }
        files.into_iter().for_each(|f| app.open(f));
        app
    }

    #[cfg(test)]
    pub fn is_busy(&self) -> bool {
        !self.busy.is_empty()
    }

    pub fn toast(&mut self, text: impl Into<String>, bad: bool) {
        self.toasts.push((text.into(), bad, Instant::now()));
    }

    /// Does something slow away from the window, then lets `then` use the result.
    pub fn work<T: Send + 'static>(&mut self, what: &str, job: impl FnOnce() -> Result<T> + Send + 'static, then: impl FnOnce(&mut App, T) + Send + 'static) {
        self.jobs += 1;
        let (n, send, ctx) = (self.jobs, self.send.clone(), self.ctx.clone());
        self.busy.push((n, what.into()));
        // Listed with everybody's work, so that it can be seen and stopped there too.
        let listed = self.studio.jobs.begin(what, Author::User, None);
        std::thread::spawn(move || {
            let mut result = kanade_core::fail("");
            let ended = listed.run(|| { result = job(); result.as_ref().map(|_| "".into()).map_err(Clone::clone) });
            if ended.is_err_and(|e| !e.0.is_empty() && result.as_ref().is_err_and(|x| x.0.is_empty() || listed.is_stopped())) { result = kanade_core::fail(if listed.is_stopped() { "" } else { "Kanade failed while doing this" }) }
            let _ = send.send(Box::new(move |app: &mut App| {
                app.busy.retain(|b| b.0 != n);
                match result {
                    Ok(v) => then(app, v),
                    // An empty text means the user changed their mind.
                    Err(e) if e.0.is_empty() => {}
                    Err(e) => app.toast(e.0, true),
                }
            }));
            ctx.request_repaint();
        });
    }

    pub fn view(&mut self, s: &Shown) -> &mut View {
        self.views.entry(s.id).or_insert_with(|| View::new(&s.p))
    }

    /// Chooses a track, and something on it to work with.
    pub fn choose(&mut self, s: &Shown, track: Id) {
        let there = self.on(s, track);
        let v = self.view(s);
        v.lost = None;
        if v.track == track { return }
        (v.track, v.roll.fitted) = (track, false);
        v.effect = there.p.track(track).ok().and_then(|t| t.effects.first()).map(|e| e.id);
        self.settle(s);
    }
    /// What was chosen may be gone, or belong to another track.
    fn settle(&mut self, s: &Shown) {
        let song = s;
        if let Some((track, pattern, instead)) = self.view(s).lost {
            let back = self.on(s, track).p.track(track).is_ok();
            let v = self.view(s);
            if back && v.track == instead { (v.track, v.pattern, v.roll.fitted) = (track, pattern, false) }
            if back || v.track != instead { v.lost = None }
        }
        let s = &self.wide(s);
        let v = self.view(s);
        if s.p.track(v.track).is_err() {
            let instead = s.p.rows().next().map_or(MASTER, |t| t.id);
            v.lost = Some((v.track, v.pattern, instead));
            v.track = instead;
        }
        let on: Vec<_> = { let mut l: Vec<_> = s.p.clips.iter().filter(|c| c.track == v.track).collect(); l.sort_by(|a, b| a.start.total_cmp(&b.start)); l };
        let track = s.p.track(v.track).ok();
        let gone = v.pattern.is_none_or(|q| s.p.pattern(q).is_err());
        // A pattern that lies nowhere yet can be looked at from any track.
        let elsewhere = v.pattern.is_some_and(|q| s.p.clips.iter().any(|c| c.pattern() == Some(q)) && !on.iter().any(|c| c.pattern() == Some(q)));
        if track.is_some_and(|t| t.instrument().is_some()) && (gone || elsewhere) {
            let new = on.iter().find_map(|c| c.pattern());
            if v.pattern != new { (v.pattern, v.roll.fitted) = (new, false) }
        } else if gone {
            v.pattern = None;
        }
        if track.is_some_and(|t| t.source == Source::Recordings) && !on.iter().any(|c| Some(c.id) == v.piece) { v.piece = on.first().map(|c| c.id) }
        if v.piece.is_some_and(|c| s.p.clip(c).is_err()) { v.piece = None }
        if v.thread.is_some_and(|c| s.p.comment(c).is_err()) { v.thread = None }
        v.clips.retain(|c| s.p.clip(*c).is_ok());
        let now = heard(&song.p);
        let new = now > std::mem::replace(&mut v.heard, now);
        if new && let Some(r) = song.p.comments.iter().flat_map(|c| &c.thread).filter(|r| r.agent.is_some()).max_by_key(|r| r.at) {
            let text: String = r.text.chars().take(120).collect();
            self.toast(format!("{} answered: {text}", r.agent.as_deref().unwrap_or("Assistant")), false);
        }
    }
    /// The track whose notes are being written, which stays while a shared track is chosen.
    pub fn player(&mut self, s: &Shown) -> Option<Id> {
        let v = self.view(s);
        let plays = |t: Id| s.p.track(t).is_ok_and(|t| t.instrument().is_some());
        Some(v.track).filter(|t| plays(*t)).or_else(|| s.p.clips.iter().find(|c| c.pattern().is_some() && c.pattern() == v.pattern).map(|c| c.track)).or_else(|| s.p.rows().map(|t| t.id).find(|t| plays(*t)))
    }

    /// The song as something can be seen in it. A track, a pattern or an effect that is only proposed is seen in the song
    /// on trial, and changes to it go into the idea it comes from.
    pub fn on(&mut self, s: &Shown, id: Id) -> Shown {
        let has = |p: &Project| p.track(id).is_ok() || p.pattern(id).is_ok() || p.effects().any(|e| e.id == id);
        if s.idea.is_some() || has(&s.p) { return s.clone() }
        let Some(k) = self.sketch(s).filter(|k| has(&k.song)) else { return s.clone() };
        let Some(idea) = self.table(s).home(&s.p, id) else { return s.clone() };
        self.tried(s, &k, idea)
    }
    fn tried(&self, s: &Shown, k: &crate::ideas::Sketch, idea: SongId) -> Shown {
        let Ok(song) = self.studio.song(idea) else { return s.clone() };
        Shown { song, p: k.song.clone(), notes: k.heard(), idea: Some(idea), ..s.clone() }
    }
    /// The song as one side of a track is heard in it: its sound, its level, one of its effects. While an idea changes that
    /// side, this is the song on trial, and changes to it go into the idea.
    pub fn side(&mut self, s: &Shown, track: Id, side: Side) -> Shown {
        let there = self.on(s, track);
        if there.idea.is_some() { return there }
        let Some(k) = self.sketch(s) else { return there };
        match self.table(s).changes_side(track, side) { Some(idea) => self.tried(s, &k, idea), None => there }
    }
    /// The same for what is chosen: the track, or the pattern in the piano roll.
    pub fn wide(&mut self, s: &Shown) -> Shown {
        let v = self.view(s);
        let (track, pattern) = (v.track, v.pattern);
        let there = self.on(s, track);
        match pattern { Some(q) if there.idea.is_none() => self.on(s, q), _ => there }
    }
    /// The shown song, as something can be seen in it.
    pub fn shown_with(&mut self, id: Option<Id>) -> Option<Shown> {
        let s = self.shown()?;
        Some(match id { Some(i) => self.on(&s, i), None => s })
    }

    /// Changes the shown song as one step.
    pub fn edit<T>(&mut self, s: &Shown, label: &str, change: impl FnOnce(&mut Project) -> Result<T>) -> Option<T> {
        let r = match s.idea { Some(i) => self.studio.edit_idea(s.id, i, None, label, change), None => s.song.lock().edit(Author::User, label, change) };
        r.map_err(|e| self.toast(e.0, true)).ok()
    }

    /// Changes the shown song while something is being dragged: all of it is one step.
    pub fn drag<T>(&mut self, s: &Shown, gesture: &str, label: &str, change: impl FnOnce(&mut Project) -> Result<T>) -> Option<T> {
        self.gesture = Some((s.place(), Instant::now()));
        let gesture = format!("{gesture} {}", self.presses);
        let r = match s.idea { Some(i) => self.studio.edit_idea(s.id, i, Some(&gesture), label, change), None => s.song.lock().drag(Author::User, &gesture, label, change) };
        r.map_err(|e| self.toast(e.0, true)).ok()
    }

    pub fn wave(&self, path: &PathBuf) -> Option<Arc<Vec<(f32, f32)>>> {
        let mut w = self.waves.lock().unwrap_or_else(|e| e.into_inner());
        match w.get(path) {
            Some(found) => found.clone(),
            None => {
                w.insert(path.clone(), None);
                let _ = self.wave_jobs.send(path.clone());
                None
            }
        }
    }

    pub fn save_settings(&mut self) {
        let mine = self.settings.clone();
        self.studio.settings.change(|x| *x = mine);
        self.known = self.studio.settings.changes();
    }

    /// An agent may have changed the settings, or want to show something.
    fn listen_to_agents(&mut self) {
        let now = self.studio.settings.changes();
        if now != self.known {
            let old = std::mem::replace(&mut self.settings, self.studio.settings.get());
            self.known = now;
            if old.theme != self.settings.theme { apply(&self.ctx, THEMES[self.settings.theme.min(THEMES.len() - 1)]) }
            if old.plugin_folders != self.settings.plugin_folders || old.fl_instruments != self.settings.fl_instruments { self.browser.look_again() }
        }
        let wish = self.studio.view.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(w) = wish {
            self.now = Some(w.song);
            let Some(s) = self.shown() else { return };
            use kanade_studio::tools::Panel;
            // Something that is only proposed is found on trial.
            let there = [w.track, w.pattern, w.effect].into_iter().flatten().map(|i| self.on(&s, i)).find(|x| x.idea.is_some()).unwrap_or(s.clone());
            let on = w.track.or_else(|| there.p.clips.iter().find(|c| w.pattern.is_some() && c.pattern() == w.pattern).map(|c| c.track));
            if let Some(t) = on { self.choose(&s, t) }
            if let Some(c) = w.comment { comments::open(self, &s, c) }
            if let Some(r) = &w.hear {
                // Asked for twice, it begins again.
                self.preview.iter_mut().for_each(|v| v.path = PathBuf::new());
                self.taste(r);
            }
            if let Some(e) = w.effect {
                if let Some(t) = there.p.tracks.iter().find(|t| t.effects.iter().any(|x| x.id == e)) { self.choose(&s, t.id) }
                self.view(&s).effect = Some(e);
                self.nodes.effect = Some(e);
            } else if w.track.is_some() { self.nodes.effect = None }
            let v = self.view(&s);
            if let Some(q) = w.pattern { (v.pattern, v.roll.fitted) = (Some(q), false) }
            v.tab = w.panel.map(|p| match p {
                Panel::PianoRoll => Tab::Roll,
                Panel::Mixer => Tab::Mixer,
                Panel::Sound => Tab::Sound,
                Panel::SoundEditor => Tab::Nodes,
                Panel::Helper => Tab::Helper,
                Panel::Playlist => Tab::Playlist,
                Panel::Browser => Tab::Browser,
                Panel::Comments => Tab::Comments,
                Panel::Layers => Tab::Layers,
                Panel::Collection => Tab::Collection,
                Panel::Ideas => Tab::Ideas,
                Panel::Versions => Tab::Versions,
                Panel::Scripts => Tab::Scripts,
            }).or(v.tab);
        }
    }

    /// Tells assistants what the user looks at and has chosen, so that "this" means something.
    fn point(&mut self, s: Option<&Shown>) {
        let f = s.map(|s| {
            let mut seen: Vec<String> = self.places.keys().map(|t| t.name().to_owned()).collect();
            seen.sort();
            let at_work = match self.focus { Focus::Timeline => Tab::Playlist, Focus::Roll => Tab::Roll, Focus::Nodes => Tab::Nodes }.name().to_owned();
            let v = self.view(s);
            kanade_studio::together::Focus { song: s.id, seen, at_work, track: Some(v.track), pattern: v.pattern, notes: if v.pattern.is_some() { v.roll.chosen.clone() } else { vec![] }, clips: v.clips.iter().copied().collect(), area: v.area.clone(), comment: v.thread }
        });
        self.studio.together.look(f);
    }

    pub fn watch_mouse(&mut self, ui: &Ui) {
        let (pressed, down) = ui.input(|i| (i.pointer.any_pressed(), i.pointer.any_down()));
        self.presses += pressed as u64;
        if pressed { self.fresh_press = Some(ui.ctx().viewport_id()) }
        self.held |= down;
    }

    /// What is being dragged goes with the mouse.
    pub fn carried(&self, ui: &Ui) {
        if let (Some(g), Some(at)) = (DragAndDrop::payload::<Gift>(ui.ctx()), ui.input(|i| i.pointer.hover_pos())) {
            let p = ui.ctx().layer_painter(LayerId::new(Order::Tooltip, egui::Id::unique("carried")));
            let text = p.layout_no_wrap(g.name(), FontId::proportional(12.5), th().text);
            let r = Rect::from_min_size(at + vec2(14.0, 10.0), text.size() + vec2(20.0, 10.0));
            shadow(&p, r, 6.0, 12, 3, 120);
            plate(&p, r, 6.0, lift(th().raised, 14), th().raised, Some(th().accent));
            p.galley(r.min + vec2(10.0, 5.0), text, th().text);
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }
    }

    /// Begins or ends a recording. With `from` the song plays along.
    pub fn record(&mut self, s: &Shown, from: Option<f64>) {
        let (studio, id) = (self.studio.clone(), s.id);
        if s.status.recording.is_some() {
            self.work("Saving the recording", move || studio.record_end(id, &Author::User), |app, r| {
                let name = r.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                match r.peak {
                    x if x < 0.003 => app.toast("The recording is silent. Is the right input chosen in File, Settings?", true),
                    x if x > 0.99 => app.toast(format!("{name} was too loud and distorts. Turn the input down"), true),
                    _ if r.clip.is_some() => app.toast(format!("{name} is on the track \"Recording\""), false),
                    _ => app.toast(format!("{name} is in the browser, under Your sounds. Right-click it to play it on the keyboard"), false),
                }
                app.browser.show_recordings(&app.studio.recordings);
            });
        } else {
            self.work("Starting to record", move || studio.record(id, from), |_, _| ());
        }
    }

    pub fn create(&mut self) {
        self.now = Some(self.studio.workspace.create(Project::default()).id);
    }

    pub fn open(&mut self, path: PathBuf) {
        let studio = self.studio.clone();
        self.work("Opening", move || { let s = studio.workspace.open(&path)?; Ok((s.id, path)) }, |app, (id, path)| {
            app.now = Some(id);
            app.settings.recent.retain(|r| *r != path);
            app.settings.recent.insert(0, path);
            app.settings.recent.truncate(12);
            app.save_settings();
        });
    }

    pub fn ask_open(&mut self) {
        let studio = self.studio.clone();
        self.work("Opening", move || {
            let list = FileDialog::new().add_filter("Kanade song", &["kanade"]).pick_files().unwrap_or_default();
            list.iter().map(|p| Ok((studio.workspace.open(p)?.id, p.clone()))).collect::<Result<Vec<_>>>()
        }, |app, list| list.into_iter().for_each(|x| app.open(x.1)));
    }

    /// Saves a song so that programs like git can read it, and goes on working there.
    fn save_text(&mut self, id: SongId, name: String) {
        let studio = self.studio.clone();
        self.work("Saving", move || {
            let safe: String = name.chars().filter(|c| !"\\/:*?\"<>|".contains(*c)).collect();
            let Some(f) = FileDialog::new().add_filter("Folder of text", &["kanade"]).set_file_name(format!("{safe} text.kanade")).save_file() else { return kanade_core::fail("") };
            studio.save_as(id, Some(&f.with_extension("kanade")), false, Some(true))
        }, |app, path| {
            app.toast(format!("Saved as the folder {}", path.file_name().unwrap_or_default().to_string_lossy()), false);
            app.settings.recent.retain(|r| *r != path);
            app.settings.recent.insert(0, path);
            app.save_settings();
        });
    }

    /// Saves a song, asking where when that is not known yet. `then` runs after it worked.
    pub fn save(&mut self, id: SongId, elsewhere: bool, pack: bool, then: impl FnOnce(&mut App) + Send + 'static) {
        let Ok(song) = self.studio.song(id) else { return };
        let (known, name) = { let s = song.lock(); (s.path.clone(), s.project().name.clone()) };
        let studio = self.studio.clone();
        self.work("Saving", move || {
            let path = if elsewhere || known.is_none() || known.as_ref().is_some_and(|p| p.starts_with(home())) {
                let safe: String = name.chars().filter(|c| !"\\/:*?\"<>|".contains(*c)).collect();
                match FileDialog::new().add_filter("Kanade song", &["kanade"]).set_file_name(format!("{safe}.kanade")).save_file() {
                    Some(p) => Some(p.with_extension("kanade")),
                    None => return kanade_core::fail(""),
                }
            } else {
                None
            };
            studio.save(id, path.as_deref(), pack)
        }, move |app, path| {
            app.toast(format!("Saved {}", path.file_name().unwrap_or_default().to_string_lossy()), false);
            app.settings.recent.retain(|r| *r != path);
            app.settings.recent.insert(0, path);
            app.save_settings();
            then(app);
        });
    }

    pub fn close(&mut self, id: SongId, discard: bool) {
        let dirty = self.studio.song(id).is_ok_and(|s| s.lock().is_dirty());
        if dirty && !discard {
            self.dialogs.closing = Some(id);
            return;
        }
        self.views.remove(&id);
        self.chords.remove(&id);
        if self.now == Some(id) {
            self.now = self.studio.workspace.songs().iter().map(|s| s.id).rfind(|i| *i != id);
        }
        let studio = self.studio.clone();
        self.work("Closing", move || studio.close(id, true), |_, _| ());
    }

    pub fn shown(&mut self) -> Option<Shown> {
        let songs = self.studio.workspace.songs();
        if !songs.iter().any(|s| Some(s.id) == self.now) {
            self.now = songs.last().map(|s| s.id);
        }
        let id = self.now?;
        let song = self.studio.song(id).ok()?;
        let live = self.studio.live(id).ok()?;
        let (p, revision) = { let s = song.lock(); (s.project().clone(), s.revision()) };
        let (chords, notes) = match self.chords.get(&id) {
            Some((r, c, n)) if *r == revision => (c.clone(), n.clone()),
            _ => {
                let c = Arc::new(theory::chords(&midi::heard(&p), p.end(), p.beats_per_bar as f64));
                let n = Arc::new(midi::song_notes(&p));
                self.chords.insert(id, (revision, c.clone(), n.clone()));
                (c, n)
            }
        };
        Some(Shown { id, status: live.status(), clock: p.clock(), song, p, live, chords, notes, idea: None })
    }

    /// Plays a recording once, beside the song.
    pub fn listen_to(&mut self, path: PathBuf) {
        self.listen_at(path, -4.0)
    }
    /// The same at a chosen level, in dB.
    pub fn listen_at(&mut self, path: PathBuf, gain_db: f32) {
        self.listen_with(path.clone(), move || {
            let seconds = Sample::read(&path)?.seconds();
            let mut p = Project::default();
            let t = p.add_track("Listen", Source::Recordings);
            p.add_clip(t, 0.0, seconds * 2.0, Content::Audio { path, seconds, gain_db, fade_in: 0.0, fade_out: 0.0, semitones: 0.0, reverse: false, effects: vec![] })?;
            Ok(p)
        })
    }
    /// A few notes with a ready-made sound, or a tune through a ready-made effect.
    pub fn taste(&mut self, r: &kanade_studio::ready::Ready) {
        if let Some(s) = kanade_studio::sources::missing(&r.patch).first() {
            self.dialogs.offer = Some((s.name.clone(), format!("The recordings of {} are not on this computer yet.", r.patch.name)));
            if self.studio.is_fetching() { self.toast("Its recordings are on their way", false) }
            return;
        }
        let r = r.clone();
        self.listen_with(taste_of(&r), move || kanade_studio::ready::taste(&r))
    }
    /// Plays a small song of its own, known by `path`. Asked for the same again, it stops.
    fn listen_with(&mut self, path: PathBuf, make: impl FnOnce() -> kanade_core::Result<Project> + Send + 'static) {
        if self.preview.is_none() {
            let place = Studio::new(&std::env::temp_dir().join("kanade-listen"));
            let (output, block) = (self.settings.output.clone(), self.settings.block);
            place.settings.change(|x| (x.output, x.block) = (output, block));
            let song = place.workspace.create(Project::default());
            if let Ok(live) = place.live(song.id) {
                self.preview = Some(Preview { song, live, path: PathBuf::new() });
            }
        }
        let Some(v) = &mut self.preview else { return };
        v.live.stop();
        if v.path == path && v.live.status().playing {
            return;
        }
        v.path = path;
        let (song, live) = (v.song.clone(), v.live.clone());
        self.work("Loading", move || {
            let made = make()?;
            song.lock().edit(Author::User, "Listen", |p| { *p = made; Ok(()) })?;
            live.ready();
            live.play(Some(0.0));
            Ok(())
        }, |_, _| ());
    }

    pub fn keys(&mut self, s: &Shown) {
        if self.ctx.egui_wants_keyboard_input() || self.dialogs.open() {
            return;
        }
        let hit = |m: Modifiers, k: egui::Key| self.ctx.input_mut(|i| i.consume_key(m, k));
        let (ctrl, shift, none) = (Modifiers::COMMAND, Modifiers::SHIFT, Modifiers::NONE);
        let (play, start, redo, undo) = (hit(none, egui::Key::Space), hit(none, egui::Key::Home), hit(ctrl | shift, egui::Key::Z) || hit(ctrl, egui::Key::Y), hit(ctrl, egui::Key::Z));
        let (save_as, save, open, new, export, close) = (hit(ctrl | shift, egui::Key::S), hit(ctrl, egui::Key::S), hit(ctrl, egui::Key::O), hit(ctrl, egui::Key::N), hit(ctrl, egui::Key::E), hit(ctrl, egui::Key::W));
        let (settings, check) = (hit(ctrl, egui::Key::Comma), hit(none, egui::Key::F9));
        let tab = [(egui::Key::F4, Tab::Nodes), (egui::Key::F5, Tab::Roll), (egui::Key::F6, Tab::Mixer), (egui::Key::F7, Tab::Sound), (egui::Key::F8, Tab::Layers)].into_iter().find(|x| hit(none, x.0)).map(|x| x.1);
        if play { self.play_or_stop(s) }
        if start { s.live.seek(0.0) }
        if undo { self.undo(s) }
        if redo { self.redo(s) }
        if save_as || save { self.save(s.id, save_as, false, |_| ()) }
        if open { self.ask_open() }
        if new { self.create() }
        if close { self.close(s.id, false) }
        if export { self.dialogs.start_export(s) }
        if check { crate::helper::check(self, s) }
        if settings { self.dialogs.settings = true }
        if tab.is_some() { self.view(s).tab = tab }
        match self.focus {
            Focus::Timeline => timeline::keys(self, s),
            Focus::Roll => { let s = self.wide(s); roll::keys(self, &s) }
            Focus::Nodes => { let s = self.in_nodes(s); crate::nodes::keys(self, &s) }
        }
    }

    pub fn play_or_stop(&mut self, s: &Shown) {
        let s = &self.wide(s);
        let open = self.places.contains_key(&Tab::Roll);
        let pattern = self.view(s).pattern.filter(|q| open && s.p.pattern(*q).is_ok());
        // Space plays what one is working on.
        match pattern {
            _ if s.status.recording.is_some() => self.record(s, None),
            _ if s.status.playing => s.live.stop(),
            Some(q) if self.focus == Focus::Roll => { let on = self.player(s); s.live.play_pattern(q, on, 0.0) }
            _ => s.live.play(None),
        }
    }
    /// What the user did last to the idea that is looked at comes first.
    fn undone_there(&mut self, s: &Shown, back: bool) -> Option<String> {
        let idea = self.wide(s).idea?;
        self.studio.undo_idea(s.id, idea, back)
    }
    pub fn undo(&mut self, s: &Shown) {
        if let Some(l) = self.undone_there(s, true) { return self.toast(format!("Undone in the idea: {l}"), false) }
        let done = s.song.lock().undo();
        if let Some(l) = done { self.toast(format!("Undone: {l}"), false) }
    }
    pub fn redo(&mut self, s: &Shown) {
        if let Some(l) = self.undone_there(s, false) { return self.toast(format!("Redone in the idea: {l}"), false) }
        let done = s.song.lock().redo();
        if let Some(l) = done { self.toast(format!("Redone: {l}"), false) }
    }

    fn top_bar(&mut self, ui: &mut Ui, rect: Rect, s: Option<&Shown>) {
        let t = th();
        let p = ui.painter().clone();
        plate(&p, rect, 0.0, lift(t.panel, 8), t.panel, None);
        p.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, lift(t.bg, -10)));
        let y = rect.center().y;
        logo(&p, Rect::from_center_size(pos2(28.0, y), Vec2::splat(26.0)));
        label(&p, "Kanade", pos2(50.0, y), Align2::LEFT_CENTER, 15.0, true, t.text, 90.0);

        let menus = Rect::from_min_max(pos2(118.0, y - 14.0), pos2(420.0, y + 14.0));
        // How wide they are depends on the typeface.
        let menus = ui.scope_builder(UiBuilder::new().max_rect(menus).layout(Layout::left_to_right(Align::Center)), |ui| {
            let v = ui.visuals_mut();
            v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            v.widgets.inactive.bg_stroke = Stroke::NONE;
            v.widgets.inactive.fg_stroke.color = t.dim;
            ui.spacing_mut().item_spacing.x = 2.0;
            self.menus(ui, s);
        }).response.rect;

        let middle = Rect::from_center_size(pos2(rect.center().x.max(menus.right() + 238.0), y), vec2(460.0, 36.0));
        plate(&p, middle, 9.0, lift(t.well, 2), lift(t.well, 7), Some(lift(t.line, -10)));
        if let Some(s) = s {
            self.transport(ui, middle, s);
        }

        let mut x = rect.right() - 14.0;
        if let Some(s) = s {
            let load = (s.status.load * 100.0).round();
            label(&p, format!("CPU {load:.0} %"), pos2(x, y), Align2::RIGHT_CENTER, 11.5, false, if load > 70.0 { BAD } else { t.dim }, 70.0);
            x -= 66.0;
            let r = Rect::from_min_max(pos2(x - 66.0, y - 14.0), pos2(x, y + 14.0));
            if button(ui, r, "export", "Export", Kind::Accent, 13.0).on_hover_text("Write a sound file (Ctrl+E)").clicked() {
                self.dialogs.start_export(s);
            }
            x -= 80.0;
        }
        let names = self.agents.as_ref().map(|a| a.names()).unwrap_or_default();
        let waits = self.studio.together.waiting();
        let (text, c) = match names.len() {
            _ if !waits.is_empty() => (format!("{} waits for you", waits[0].0), WARM),
            0 => ("No agent".to_string(), t.faint),
            1 => (names[0].clone(), GOOD),
            n => (format!("{n} agents"), GOOD),
        };
        let room = x - middle.right() - 14.0;
        if room > 60.0 {
            let w = (ui.painter().layout_no_wrap(text.clone(), FontId::proportional(13.0), t.text).size().x + 38.0).min(room);
            let pill = Rect::from_min_max(pos2(x - w, y - 14.0), pos2(x, y + 14.0));
            let r = ui.interact(pill, ui.scope_id().with("agents"), Sense::click());
            plate(&p, pill, 14.0, mix(c, t.bg, 0.78), mix(c, t.bg, 0.82), Some(mix(c, t.bg, 0.55)));
            dot(&p, pill.left_center() + vec2(15.0, 0.0), 3.5, c);
            label(&p, text, pill.left_center() + vec2(26.0, 0.0), Align2::LEFT_CENTER, 12.0, false, mix(c, t.text, 0.6), w - 34.0);
            Popup::menu(&r).width(330.0).show(|ui| {
                // Menus stretch lines to their width, which pulls the letters of a path apart.
                ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                if names.is_empty() {
                    ui.label("Any assistant that speaks MCP can work here, each on its own song or together with you.");
                } else {
                    names.iter().for_each(|n| { ui.label(format!("{n} is connected")); });
                    if !waits.is_empty() { ui.label("It goes on as soon as you keep some of its ideas, send comments on them, or write a comment on a part of the song."); }
                    ui.separator();
                }
                ui.label("Command for any other program that speaks MCP:");
                let exe = std::env::current_exe().unwrap_or_default().display().to_string();
                ui.monospace(format!("\"{exe}\" mcp"));
                if ui.button("Connect an assistant...").on_hover_text("Claude Code, Codex or Antigravity").clicked() {
                    (self.dialogs.settings, self.dialogs.group) = (true, dialogs::ASSISTANTS);
                    ui.close();
                }
                });
            });
        }
    }

    fn menus(&mut self, ui: &mut Ui, s: Option<&Shown>) {
        ui.menu_button("File", |ui| {
            ui.set_min_width(210.0);
            let item = |ui: &mut Ui, text: &str, key: &str| ui.add(Button::new(text).shortcut_text(key).min_size(vec2(200.0, 24.0))).clicked();
            if item(ui, "New song", "Ctrl+N") { self.create() }
            if item(ui, "Open...", "Ctrl+O") { self.ask_open() }
            if item(ui, "Open a folder of text...", "") { self.work("Choosing", || FileDialog::new().pick_folder().ok_or(kanade_core::Error(String::new())), |app, f| if kanade_core::file::is_song(&f) { app.open(f) } else { app.toast("This folder holds no song. Such a folder ends in .kanade", true) }) }
            if !self.settings.recent.is_empty() {
                let mut chosen = None;
                ui.menu_button("Open recent", |ui| {
                    for r in &self.settings.recent {
                        if ui.button(r.file_stem().unwrap_or_default().to_string_lossy()).on_hover_text(r.display().to_string()).clicked() {
                            chosen = Some(r.clone());
                        }
                    }
                });
                if let Some(c) = chosen { self.open(c) }
            }
            let Some(s) = s else { return };
            ui.separator();
            if item(ui, "Save", "Ctrl+S") { self.save(s.id, false, false, |_| ()) }
            if item(ui, "Save as...", "Ctrl+Shift+S") { self.save(s.id, true, false, |_| ()) }
            if item(ui, "Save with all recordings inside...", "") { self.save(s.id, true, true, |_| ()) }
            if item(ui, "Save as a folder of text...", "") { self.save_text(s.id, s.p.name.clone()) }
            ui.separator();
            if item(ui, "Import MIDI...", "") { self.import_midi(s) }
            if item(ui, "Check the song", "F9") { crate::helper::check(self, s) }
            if item(ui, "Balance the tracks...", "") { crate::weigh::balance(self, s) }
            if item(ui, "Section by section...", "") { crate::weigh::scenes(self, s) }
            if item(ui, "Compare with another piece...", "") { self.beside.open = true }
            if item(ui, "Where the sounds come from...", "") { self.origins.open = true }
            if item(ui, "Export sound...", "Ctrl+E") { self.dialogs.start_export(s) }
            if item(ui, "Export MIDI...", "") {
                let p = s.p.clone();
                self.work("Writing", move || match FileDialog::new().add_filter("MIDI", &["mid"]).set_file_name(format!("{}.mid", p.name)).save_file() {
                    Some(f) => { std::fs::write(&f, midi::write(&p))?; Ok(f) }
                    None => kanade_core::fail(""),
                }, |app, f| app.toast(format!("Wrote {}", f.display()), false));
            }
            ui.separator();
            if item(ui, "Close song", "Ctrl+W") { self.close(s.id, false) }
        });
        ui.menu_button("Edit", |ui| {
            let Some(s) = s else { ui.label("No song is open"); return };
            ui.set_min_width(300.0);
            ui.horizontal(|ui| {
                if ui.button("Undo").clicked() { self.undo(s) }
                if ui.button("Redo").clicked() { self.redo(s) }
                if ui.button("Song details...").clicked() { self.dialogs.start_details(s) }
                if !s.p.markers.is_empty() && ui.button("Orders of the sections...").clicked() { self.orders.open = true }
            });
            ui.separator();
            let (steps, at): (Vec<_>, usize) = { let g = s.song.lock(); let (l, at) = g.history(); (l.iter().map(|x| (x.label.clone(), x.author.clone())).collect(), at) };
            let mut to = None;
            ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                for (i, (name, who)) in steps.iter().enumerate().rev() {
                    let who = match who { Author::User => "You", Author::Agent(n) => n };
                    let text = if i == 0 { "Start".to_string() } else { format!("{name}  ({who})") };
                    let c = if i > at { th().faint } else { th().text };
                    if ui.add(Button::new(RichText::new(text).color(c)).selected(i == at).truncate()).clicked() { to = Some(i) }
                }
            });
            if let Some(i) = to { s.song.lock().go_to(i) }
        });
        ui.menu_button("View", |ui| {
            for t in dock::ALL {
                let mut on = self.layout.has(t);
                if ui.checkbox(&mut on, t.name()).changed() { if on { self.layout.reveal(ui.ctx(), t) } else { self.layout.hide(t) } }
            }
            let panels = crate::panels::with_panels();
            if !panels.is_empty() { ui.separator(); }
            for n in panels {
                let t = Tab::Extension(n);
                let mut on = self.layout.has(t);
                if ui.checkbox(&mut on, n.title()).changed() { if on { self.layout.reveal(ui.ctx(), t) } else { self.layout.hide(t) } }
            }
            if ui.button("More extensions...").clicked() { (self.dialogs.settings, self.dialogs.group, self.dialogs.extension) = (true, dialogs::EXTENSIONS, None) }
            ui.separator();
            if ui.button("Arrange as at first").clicked() { self.layout = Default::default() }
            ui.separator();
            let mut changed = ui.checkbox(&mut self.settings.follow, "Follow while playing").changed();
            ui.separator();
            for (i, x) in THEMES.iter().enumerate() {
                if ui.radio_value(&mut self.settings.theme, i, x.name).changed() {
                    apply(ui.ctx(), *x);
                    changed = true;
                }
            }
            if changed { self.save_settings() }
        });
        if ui.button("Settings").on_hover_text("Sound, looks, folders, sound sources, assistants (Ctrl+,)").clicked() { self.dialogs.settings = true }
    }

    pub fn import_midi(&mut self, s: &Shown) {
        let song = s.song.clone();
        self.work("Reading", move || {
            let Some(f) = FileDialog::new().add_filter("MIDI", &["mid", "midi"]).pick_file() else { return kanade_core::fail("") };
            let read = midi::read(&std::fs::read(&f)?)?;
            song.lock().edit(Author::User, "Import MIDI", |p| midi::import(p, read, |_| Instrument::Synth(Synth::default())))
        }, |_, _| ());
    }

    /// Shows that the computer is listening, whoever began it.
    fn recording(&mut self, ui: &mut Ui, area: Rect, s: &Shown) {
        let Some(x) = &s.status.recording else { return };
        let t = th();
        let r = Rect::from_center_size(pos2(area.center().x, area.top() + 34.0), vec2(470.0, 44.0));
        let mut c = ui.new_child(UiBuilder::new().max_rect(r).layer_id(LayerId::new(Order::Foreground, egui::Id::unique("recording"))));
        let p = c.painter().clone();
        shadow(&p, r, 10.0, 20, 5, 150);
        plate(&p, r, 10.0, lift(t.raised, 10), t.raised, Some(BAD));
        p.circle_filled(r.left_center() + vec2(20.0, 0.0), 6.0, BAD);
        label(&p, format!("Recording  {}:{:04.1}", (x.seconds / 60.0) as u32, x.seconds % 60.0), r.left_center() + vec2(36.0, -8.0), Align2::LEFT_CENTER, 13.0, true, t.text, 180.0);
        label(&p, &x.device, r.left_center() + vec2(36.0, 9.0), Align2::LEFT_CENTER, 11.0, false, t.dim, 190.0);
        let m = Rect::from_min_size(pos2(r.left() + 240.0, r.center().y - 5.0), vec2(120.0, 10.0));
        flat(&p, m, 3.0, t.well);
        let db = 20.0 * x.level.max(1e-4).log10();
        flat(&p, Rect::from_min_size(m.min, vec2(m.width() * ((db + 60.0) / 60.0).clamp(0.0, 1.0), m.height())), 3.0, if db > -1.0 { BAD } else { GOOD });
        if button(&c, Rect::from_min_size(pos2(r.right() - 92.0, r.center().y - 14.0), vec2(80.0, 28.0)), "stop recording", "Stop", Kind::Accent, 13.0).clicked() { self.record(s, None) }
        c.advance_cursor_after_rect(r);
    }

    fn transport(&mut self, ui: &mut Ui, r: Rect, s: &Shown) {
        let t = th();
        let p = ui.painter().clone();
        let y = r.center().y;
        let spot = |x: f32| Rect::from_center_size(pos2(r.left() + x, y), vec2(28.0, 28.0));
        let press = |ui: &Ui, at: Rect, id: &str, tip: &str| {
            let x = ui.interact(at, ui.scope_id().with(id), Sense::click()).on_hover_text(tip);
            if x.hovered() { flat(ui.painter(), at, 6.0, lift(t.well, 18)) }
            x
        };
        let a = spot(24.0);
        let playing = s.status.playing;
        if press(ui, a, "play", "Play the song, or stop (Space)").clicked() { if s.status.recording.is_some() { self.record(s, None) } else if playing { s.live.stop() } else { s.live.play(None) } }
        if playing {
            for dx in [-5.0, 2.0] { flat(&p, Rect::from_min_size(a.center() + vec2(dx, -6.5), vec2(3.6, 13.0)), 1.0, t.accent) }
        } else {
            triangle(&p, [a.center() + vec2(-5.0, -7.0), a.center() + vec2(-5.0, 7.0), a.center() + vec2(7.0, 0.0)], t.accent);
        }
        let b = spot(54.0);
        if press(ui, b, "start", "Back to the start (Home)").clicked() { s.live.stop(); s.live.seek(0.0) }
        flat(&p, Rect::from_center_size(b.center(), Vec2::splat(11.0)), 2.5, t.dim);
        let c = spot(84.0);
        let looping = s.p.loop_range.is_some();
        if press(ui, c, "loop", "Repeat a part. Shift+drag on the ruler to choose it").clicked() {
            let bar = s.p.beats_per_bar as f64;
            self.edit(s, "Set the loop", |p| { p.loop_range = if looping { None } else { Some((0.0, p.end().max(bar * 4.0))) }; Ok(()) });
        }
        let ink = if looping { t.accent } else { t.faint };
        let ring: Vec<Pos2> = (0..=20).map(|i| { let a = (40.0 + 290.0 * i as f32 / 20.0).to_radians(); c.center() + vec2(a.sin(), -a.cos()) * 5.8 }).collect();
        let tip = ring[0];
        p.line(ring, Stroke::new(1.7, ink));
        triangle(&p, [tip + vec2(-4.4, 0.4), tip + vec2(2.4, 2.6), tip + vec2(1.4, -4.2)], ink);

        let d = spot(114.0);
        let on = s.status.recording.is_some();
        if press(ui, d, "record", "Record from the microphone while the song plays (choose the input in File, Settings)").clicked() { self.record(s, Some(s.status.beat)) }
        p.circle(d.center(), 6.2, if on { BAD } else { Color32::TRANSPARENT }, Stroke::new(1.8, BAD));

        let bar = s.p.beats_per_bar as f64;
        let beat = s.status.beat.max(0.0);
        let font = FontId::new(18.5, bold());
        for (x, text) in [(152.0, format!("{:.0}", (beat / bar).floor() + 1.0)), (182.0, format!("{:.0}", (beat % bar).floor() + 1.0)), (212.0, format!("{:02.0}", (beat.fract() * 100.0).floor()))] {
            p.text(pos2(r.left() + x, y), Align2::CENTER_CENTER, text, font.clone(), t.text);
        }
        for x in [168.0, 195.0] { p.text(pos2(r.left() + x, y - 1.0), Align2::CENTER_CENTER, ":", font.clone(), t.faint); }
        let sec = s.clock.seconds(beat);
        label(&p, format!("{}:{:04.1}", (sec / 60.0) as u32, sec % 60.0), pos2(r.left() + 236.0, y), Align2::LEFT_CENTER, 12.0, false, t.dim, 60.0);
        p.vline(r.left() + 286.0, y - 9.0..=y + 9.0, Stroke::new(1.0, t.line));

        let mut bpm = s.p.bpm();
        let field = Rect::from_min_size(pos2(r.left() + 292.0, y - 13.0), vec2(48.0, 26.0));
        ui.scope_builder(UiBuilder::new().max_rect(field), |ui| {
            let v = &mut ui.visuals_mut().widgets;
            for w in [&mut v.inactive, &mut v.hovered, &mut v.active] { w.weak_bg_fill = Color32::TRANSPARENT; w.bg_stroke = Stroke::NONE; }
            ui.style_mut().drag_value_text_style = TextStyle::Heading;
            ui.style_mut().text_styles.insert(TextStyle::Heading, FontId::new(15.5, bold()));
            let r = ui.put(field, DragValue::new(&mut bpm).range(20.0..=400.0).speed(0.25).max_decimals(2)).on_hover_text("Tempo. Drag, or click to type");
            if r.changed() {
                self.drag(s, "tempo", "Change the tempo", |p| { p.tempo[0].bpm = bpm; Ok(()) });
            }
        });
        label(&p, "BPM", pos2(field.right() + 2.0, y + 1.0), Align2::LEFT_CENTER, 10.5, false, t.dim, 40.0);
        let k = Rect::from_min_max(pos2(r.left() + 374.0, y - 13.0), pos2(r.right() - 6.0, y + 13.0));
        // "D in (miyako-bushi)" is too long here; the list below has the full name.
        let name = s.p.key.map_or("No key".into(), |k| k.name().split(" (").next().unwrap_or_default().to_owned());
        let kr = button(ui, k, "key", &name, Kind::Ghost, 12.5).on_hover_text("Key of the song. The piano roll shades notes outside it");
        Popup::menu(&kr).close_behavior(PopupCloseBehavior::CloseOnClickOutside).width(250.0).show(|ui| {
            let now = s.p.key;
            let mut set = None;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                for root in 0..12u8 {
                    if ui.add_sized([36.0, 24.0], Button::selectable(now.is_some_and(|k| k.root == root), theory::pitch_class_name(root, matches!(root, 1 | 3 | 8 | 10)))).clicked() {
                        set = Some(Some(Key { root, scale: now.map_or(Scale::Minor, |k| k.scale) }));
                    }
                }
            });
            ui.separator();
            ScrollArea::vertical().max_height(260.0).show(ui, |ui| for scale in Scale::ALL {
                if ui.selectable_label(now.is_some_and(|k| k.scale == scale), scale.name()).clicked() {
                    set = Some(Some(Key { root: now.map_or(2, |k| k.root), scale }));
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Guess from the notes").clicked() {
                    set = Some(theory::guess_keys(&midi::heard(&s.p)).first().map(|k| k.0));
                }
                if ui.button("None").clicked() { set = Some(None) }
            });
            if let Some(k) = set {
                self.edit(s, "Set the key", |p| { p.key = k; Ok(()) });
            }
        });
    }

    fn tabs(&mut self, ui: &mut Ui, rect: Rect) {
        let t = th();
        let p = ui.painter().clone();
        flat(&p, rect, 0.0, lift(t.bg, -4));
        let songs = self.studio.workspace.songs();
        let mut x = rect.left() + 8.0;
        let each = ((rect.width() - 60.0) / songs.len().max(1) as f32).clamp(70.0, 220.0);
        let mut close = None;
        for song in songs {
            let (name, dirty, who) = {
                let s = song.lock();
                let (l, at) = s.history();
                (s.project().name.clone(), s.is_dirty(), match &l[at].author { Author::Agent(n) => Some(n.clone()), Author::User => None })
            };
            let r = Rect::from_min_size(pos2(x, rect.top() + 3.0), vec2(each - 4.0, rect.height() - 3.0));
            let here = self.now == Some(song.id);
            let resp = ui.interact(r, ui.scope_id().with(("tab", song.id)), Sense::click());
            if here || resp.hovered() {
                let c = if here { t.panel } else { lift(t.bg, 4) };
                plate(&p, r.expand2(vec2(0.0, 4.0)).translate(vec2(0.0, 4.0)).intersect(Rect::from_min_max(r.min, r.max + vec2(0.0, 8.0))), 7.0, lift(c, 6), c, None);
            }
            if here { flat(&p, Rect::from_min_size(r.min + vec2(10.0, 0.0), vec2(r.width() - 20.0, 2.0)), 1.0, t.accent) }
            let mut end = r.right() - 24.0;
            if let Some(n) = who {
                let w = label(&p, &*n, pos2(end, r.center().y), Align2::RIGHT_CENTER, 10.0, false, mix(GOOD, t.text, 0.25), r.width() * 0.35);
                dot(&p, pos2(w.left() - 6.0, r.center().y), 2.5, GOOD);
                end = w.left() - 14.0;
            }
            label(&p, name, pos2(r.left() + 12.0, r.center().y), Align2::LEFT_CENTER, 12.0, here, if here { t.text } else { t.dim }, end - r.left() - 14.0);
            let cross = Rect::from_center_size(pos2(r.right() - 13.0, r.center().y), Vec2::splat(16.0));
            let cr = ui.interact(cross, ui.scope_id().with(("close", song.id)), Sense::click());
            if cr.hovered() { flat(&p, cross, 4.0, lift(t.panel, 18)) }
            if dirty && !cr.hovered() {
                dot(&p, cross.center(), 3.0, t.accent);
            } else if here || resp.hovered() || cr.hovered() {
                for d in [vec2(3.2, 3.2), vec2(3.2, -3.2)] { p.line_segment([cross.center() - d, cross.center() + d], Stroke::new(1.3, t.dim)); }
            }
            if resp.clicked() { self.now = Some(song.id) }
            if cr.clicked() || resp.middle_clicked() { close = Some(song.id) }
            x += each;
        }
        if let Some(id) = close { self.close(id, false) }
        let plus = Rect::from_min_size(pos2(x + 2.0, rect.top() + 4.0), vec2(26.0, rect.height() - 6.0));
        if button(ui, plus, "new song", "+", Kind::Ghost, 16.0).on_hover_text("New song (Ctrl+N)").clicked() { self.create() }
    }

    fn welcome(&mut self, ui: &mut Ui, rect: Rect) {
        let t = th();
        let c = rect.center() - vec2(0.0, 90.0);
        let p = ui.painter().clone();
        label(&p, "奏で", c - vec2(0.0, 52.0), Align2::CENTER_CENTER, 46.0, true, mix(t.accent, t.bg, 0.15), 300.0);
        label(&p, "Start a song, or let an assistant start one", c + vec2(0.0, 2.0), Align2::CENTER_CENTER, 15.0, false, t.dim, 500.0);
        if button(ui, Rect::from_center_size(c + vec2(-74.0, 44.0), vec2(136.0, 36.0)), "w-new", "New song", Kind::Accent, 14.0).clicked() { self.create() }
        if button(ui, Rect::from_center_size(c + vec2(74.0, 44.0), vec2(136.0, 36.0)), "w-open", "Open...", Kind::Plain, 14.0).clicked() { self.ask_open() }
        let recent: Vec<PathBuf> = self.settings.recent.iter().filter(|r| r.exists()).take(6).cloned().collect();
        for (i, r) in recent.into_iter().enumerate() {
            let line = Rect::from_center_size(c + vec2(0.0, 100.0 + i as f32 * 30.0), vec2(360.0, 27.0));
            if button(ui, line, ("recent", i), &r.file_stem().unwrap_or_default().to_string_lossy(), Kind::Ghost, 13.0).on_hover_text(r.display().to_string()).clicked() { self.open(r) }
        }
    }

    /// Lets the level displays fall gently between two readings.
    fn read_levels(&mut self, s: &Shown) {
        let fall = (self.last_frame.elapsed().as_secs_f32() * 0.9).min(0.2);
        self.last_frame = Instant::now();
        let Some(shared) = s.live.shared() else { return };
        for (id, slot) in &s.status.meters {
            let l = self.levels.entry(*id).or_default();
            let new = shared.take_peak(*slot).map(|x| if x > 0.0 { fader_place(kanade_engine::db(x)) } else { 0.0 });
            for i in 0..2 {
                l.now[i] = new[i].max(l.now[i] - fall);
                l.hold[i] = l.now[i].max(l.hold[i] - fall * 0.25);
            }
        }
        if s.status.playing || self.levels.values().any(|l| l.hold[0].max(l.hold[1]) > 0.01) {
            self.ctx.request_repaint_after(Duration::from_millis(16));
        }
    }

    fn footer(&mut self, ui: &mut Ui, rect: Rect, s: Option<&Shown>) {
        let p = ui.ctx().layer_painter(LayerId::new(Order::Tooltip, egui::Id::unique("toasts")));
        let t = th();
        self.toasts.retain(|x| x.2.elapsed() < Duration::from_secs(if x.1 { 9 } else { 3 }));
        let mut y = rect.bottom() - 14.0;
        let mut show = |text: &str, c: Color32| {
            let g = p.layout(text.to_owned(), FontId::proportional(13.5), t.text, 420.0);
            let r = Rect::from_min_max(pos2(rect.right() - g.size().x - 48.0, y - g.size().y - 18.0), pos2(rect.right() - 14.0, y));
            shadow(&p, r, 8.0, 16, 4, 140);
            plate(&p, r, 8.0, lift(t.raised, 10), t.raised, Some(mix(c, t.line, 0.5)));
            dot(&p, pos2(r.left() + 14.0, r.center().y), 3.5, c);
            p.galley(r.min + vec2(24.0, 9.0), g, t.text);
            y = r.top() - 8.0;
            r
        };
        for (text, bad, _) in self.toasts.iter().rev().take(4) { show(text, if *bad { BAD } else { GOOD }); }
        let jobs = self.studio.jobs.running();
        for j in &jobs {
            let by = match &j.by { Author::User => String::new(), Author::Agent(a) => format!("  for {a}") };
            let r = show(&format!("{}{by}{}", j.what, if j.is_stopped() { "  stopping..." } else { "...      " }), t.accent);
            let x = j.progress();
            if x > 0.0 { flat(&p, Rect::from_min_size(pos2(r.left() + 10.0, r.bottom() - 4.0), vec2((r.width() - 20.0) * x, 2.0)), 1.0, t.accent) }
            if j.is_stopped() { continue }
            let c = Rect::from_center_size(pos2(r.right() - 15.0, r.center().y), Vec2::splat(20.0));
            let above = Ui::new(ui.ctx().clone(), egui::Id::unique(("job", j.id)), UiBuilder::new().layer_id(LayerId::new(Order::Tooltip, egui::Id::unique("toasts"))).max_rect(c));
            let hit = above.interact(c, egui::Id::unique(("stop job", j.id)), Sense::click()).on_hover_text("Stop it");
            let ink = Stroke::new(1.4, if hit.hovered() { t.text } else { t.faint });
            let q = c.shrink(6.0);
            p.line_segment([q.left_top(), q.right_bottom()], ink);
            p.line_segment([q.right_top(), q.left_bottom()], ink);
            if hit.clicked() { j.stop() }
        }
        if let Some(s) = s {
            for x in s.status.problems.iter().take(3) { show(x, WARM); }
            if let Some((done, all)) = s.status.loading {
                let r = show(&format!("Getting recordings ready, {done} of {all}. The song can play after that"), t.accent);
                flat(&p, Rect::from_min_size(pos2(r.left() + 10.0, r.bottom() - 4.0), vec2((r.width() - 20.0) * done as f32 / all as f32, 2.0)), 1.0, t.accent);
                self.ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        if !self.toasts.is_empty() || !self.busy.is_empty() || !jobs.is_empty() { self.ctx.request_repaint_after(Duration::from_millis(200)) }
    }

    fn take_shot(&mut self) {
        let Some(shot) = &mut self.shot else { return };
        // Work that has begun belongs in the picture.
        if shot.frames > 40 && !self.busy.is_empty() { return self.ctx.request_repaint() }
        shot.frames += 1;
        let frame = shot.frames;
        self.ctx.request_repaint();
        if let (20, Some(s)) = (frame, self.shown()) {
            // What to show in the picture, such as KANADE_TAB=roll,play,track2
            for word in std::env::var("KANADE_TAB").unwrap_or_default().split(',') {
                let v = self.view(&s);
                match word {
                    "roll" => v.tab = Some(Tab::Roll),
                    "swells" => v.roll.swells = true,
                    "mixer" => v.tab = Some(Tab::Mixer),
                    "orders" => self.orders.open = true,
                    "layers" => v.tab = Some(Tab::Layers),
                    "collection" => v.tab = Some(Tab::Collection),
                    "scripts" => v.tab = Some(Tab::Scripts),
                    "versions" => v.tab = Some(Tab::Versions),
                    "ideas" => v.tab = Some(Tab::Ideas),
                    w if w.starts_with("idea") => if let Some(o) = self.table(&s).offers.get(w[4..].parse().unwrap_or(0)) { self.turn(&s, o.idea.id, &o.parts(), true) },
                    "comments" => v.tab = Some(Tab::Comments),
                    "helper" => v.tab = Some(Tab::Helper),
                    "out" => self.layout.take_out(Tab::Mixer),
                    w if w.starts_with("settings") => (self.dialogs.settings, self.dialogs.group) = (true, w[8..].parse().unwrap_or(0)),
                    "sound" => v.tab = Some(Tab::Sound),
                    "nodes" => v.tab = Some(Tab::Nodes),
                    "groups" => self.browser.open_groups(&["Bowed strings", "Winds", "Pads"]),
                    "real" => for s in kanade_studio::sources::all().iter().take(1) {
                        self.browser.open_groups(&[&s.title]);
                        for f in ["Brass", "Percussion"] { self.browser.show_recordings(&std::path::Path::new("collection").join(&s.title).join(f)) }
                    },
                    w if w.starts_with("key") => { let (t, k) = (v.track, w[3..].parse().unwrap_or(57)); s.live.ready(); s.live.key(t, k, Some(0.8)) }
                    "play" => {
                        // The picture needs movement, not noise.
                        let _ = s.song.lock().edit(Author::User, "Quiet", |p| { p.track_mut(MASTER)?.gain_db = -100.0; Ok(()) });
                        s.live.ready();
                        s.live.play(Some(66.0));
                    }
                    "window" => {
                        s.live.ready();
                        for x in s.p.rows().filter_map(|c| s.live.plugins.get(c.id)) { if let Err(e) = x.show("Plugin") { eprintln!("{e}") } }
                    }
                    "export" => self.dialogs.start_export(&s),
                    "origins" => self.origins.open = true,
                    "balance" => crate::weigh::balance(self, &s),
                    "sections" => crate::weigh::scenes(self, &s),
                    "hides" => { crate::weigh::balance(self, &s); crate::weigh::cover(self, &s) }
                    "extensions" => (self.dialogs.settings, self.dialogs.group) = (true, dialogs::EXTENSIONS),
                    w if w.starts_with("page:") => (self.dialogs.settings, self.dialogs.group, self.dialogs.extension) = (true, dialogs::EXTENSIONS, Some(w[5..].into())),
                    w if w.starts_with("panel:") => v.tab = Some(Tab::Extension(crate::panels::Name(crate::panels::lasting(&w[6..])))),
                    "assistants" => (self.dialogs.settings, self.dialogs.group) = (true, dialogs::ASSISTANTS),
                    "models" => (self.dialogs.settings, self.dialogs.group) = (true, dialogs::MODELS),
                    "instruments" => (self.dialogs.settings, self.dialogs.group) = (true, dialogs::INSTRUMENTS),
                    "offer" => self.dialogs.offer = Some(("vsco-2-ce".into(), String::new())),
                    "compare" => if let Ok(f) = std::env::var("KANADE_BESIDE") { let t = self.view(&s).track; crate::ear::listen(self, &s, t); crate::ear::compare(self, &s, t, f.into()) },
                    "react" => { let t = self.view(&s).track; crate::ear::listen(self, &s, t); crate::ear::react(self, &s, t) }
                    "ear" => { let t = self.view(&s).track; crate::ear::listen(self, &s, t) }
                    "beside" => { self.beside.open = true; if let Ok(f) = std::env::var("KANADE_BESIDE") { crate::beside::compare(self, &s, f.into()) } }
                    "check" => crate::helper::check(self, &s),
                    _ => {
                        if let Some(n) = word.strip_prefix("track").and_then(|n| n.parse::<usize>().ok()).and_then(|n| s.p.tracks.get(n)) { self.choose(&s, n.id) }
                        let v = self.view(&s);
                        if let Some(n) = word.strip_prefix("pattern").and_then(|n| n.parse::<usize>().ok()).and_then(|n| s.p.patterns.get(n)) { v.pattern = Some(n.id) }
                        if let Some(n) = word.strip_prefix("comment").and_then(|n| n.parse::<usize>().ok()).and_then(|n| s.p.comments.get(n)) { v.thread = Some(n.id) }
                        if let Some(n) = word.strip_prefix("fx").and_then(|n| n.parse::<usize>().ok()) { v.effect = s.p.track(v.track).ok().and_then(|m| m.effects.get(n)).map(|e| e.id) }
                    }
                }
            }
        }
        let Some(shot) = &mut self.shot else { return };
        if frame == std::env::var("KANADE_FRAMES").ok().and_then(|n| n.parse().ok()).unwrap_or(170) {
            let path = shot.path.clone();
            self.ctx.send_viewport_cmd(ViewportCommand::Screenshot(ScreenshotCallback::new(move |i| {
                let data: Vec<u8> = i.pixels().iter().flat_map(|p| p.to_array()).collect();
                if let Ok(f) = std::fs::File::create(&path) {
                    let mut e = png::Encoder::new(f, i.width() as u32, i.height() as u32);
                    e.set_color(png::ColorType::Rgba);
                    let _ = e.write_header().and_then(|mut w| w.write_image_data(&data));
                }
                std::process::exit(0)
            })));
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.frame(ui);
    }
}

impl App {
    pub fn frame(&mut self, ui: &mut Ui) {
        self.held = false;
        self.fresh_press = None;
        self.watch_mouse(ui);
        self.listen_to_agents();
        while let Ok(done) = self.done.try_recv() {
            done(self);
        }
        self.take_shot();
        let s = self.shown();
        if let Some(s) = &s {
            self.settle(s);
            // The chosen track plays itself, so that changes to it are heard at once.
            let track = self.view(s).track;
            if self.looked.is_none_or(|l| (l.0, l.1) != (s.id, track) || l.2.elapsed().as_secs() >= 4) {
                self.looked = Some((s.id, track, Instant::now()));
                s.live.look(track);
            }
            self.keys(s);
            self.read_levels(s);
            self.studio.collect_trial(s.id);
            self.ideas_come_and_go(s);
        }
        let title = s.as_ref().map_or("Kanade".into(), |s| format!("{} - Kanade", s.p.name));
        if title != self.title {
            self.ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        embed::learn(ui.ctx().viewport_id(), &self.title);
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, th().bg);
        let (top, rest) = full.split_top_bottom_at_y(full.top() + 52.0);
        self.top_bar(ui, top, s.as_ref());
        let (tabs, rest) = rest.split_top_bottom_at_y(rest.top() + 30.0);
        self.tabs(ui, tabs);
        match &s {
            Some(s) => dock::show(self, ui, rest, s),
            None => self.welcome(ui, rest),
        }
        self.point(s.as_ref());
        self.carried(ui);
        if let Some(s) = &s { self.recording(ui, rest, s) }
        dialogs::show(self, ui, s.as_ref());
        self.footer(ui, full, s.as_ref());
        crate::nodes::tick(self);

        // It would cover menus, dialogs and what is being dragged.
        let covered = self.dialogs.open() || Popup::is_any_open(ui.ctx()) || DragAndDrop::has_any_payload(ui.ctx()) || s.as_ref().is_none_or(|s| s.status.recording.is_some());
        let wanted = self.embedded.take().filter(|_| !covered);
        self.placed.follow(wanted, self.fresh_press);
        let idle = !self.held;
        // The arrangement is kept once the hand is off the mouse.
        if idle && ui.input(|i| i.pointer.any_released()) {
            let now = serde_json::to_value(&self.layout).ok();
            if now != self.settings.layout {
                self.settings.layout = now;
                self.save_settings();
            }
        }
        if let Some((id, at)) = self.gesture {
            if idle && at.elapsed() > Duration::from_millis(500) {
                self.gesture = None;
                if let Ok(song) = self.studio.song(id) { song.lock().end_drag() }
            } else {
                self.ctx.request_repaint_after(Duration::from_millis(520));
            }
        }
        // While sound plays or plugins load, the status keeps changing.
        if s.as_ref().is_some_and(|s| s.status.playing || s.status.recording.is_some()) { self.ctx.request_repaint_after(Duration::from_millis(16)) } else { self.ctx.request_repaint_after(Duration::from_millis(500)) }
    }
}
