//! The sound editor: a patch as nodes and wires. Each node shows what comes out of it, and every change is heard at once.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Instant;

use eframe::egui::epaint::CubicBezierShape;
use eframe::egui::*;
use kanade_core::graph::{Join, OUT, SOURCE, owner};
use kanade_core::patch::{PartKind, SORTS, TABLES, Table, Unit};
use kanade_core::theory::note_name;
use kanade_core::{EffectKind, Formula, Id, Instrument, Patch, Result, Track, extension, fail};
use kanade_engine::scope::{Scope, Trace};
use serde_json::{Value, json};

use crate::app::{App, Focus, Gift, Shown};
use crate::files::FileDialog;
use crate::look::*;

const HEAD: f32 = 26.0;
const SCREEN: f32 = 46.0;
const ROW: f32 = 22.0;
const FOOT: f32 = 7.0;

pub struct Nodes {
    /// The track or effect that is shown, and the song it is in.
    owner: Option<(kanade_core::SongId, Id)>,
    /// The effect that is looked at instead of the track's instrument.
    pub effect: Option<Id>,
    /// What stands in the upper left corner, and how large everything is.
    corner: Vec2,
    zoom: f32,
    fitted: bool,
    pub chosen: BTreeSet<String>,
    /// A wire that is being drawn: where it comes from, and the socket it was taken from.
    wire: Option<(String, Option<(String, String)>)>,
    /// Nodes on their way to another place.
    moving: Option<Vec2>,
    /// A frame drawn to choose nodes: where it began, and what was chosen before.
    frame: Option<(Pos2, BTreeSet<String>)>,
    /// Where the mouse is on the canvas.
    mouse: Option<Pos2>,
    /// Nodes that were copied, as in the clipboard.
    pub copied: Option<String>,
    /// The list of nodes to add: where on the canvas, what it is to be connected with, and what is searched.
    adding: Option<(Pos2, Option<String>, String, bool)>,
    /// What is typed: node, socket (or a name for the node), text.
    typing: Option<(String, Option<String>, String, bool)>,
    /// A wire was dropped where something is connected already.
    asking: Option<(String, String, String, Pos2)>,
    still: Still,
    /// Keys that sound: under the mouse, and held.
    key: Option<u8>,
    hold: bool,
    held: Vec<(kanade_core::SongId, Id, u8)>,
    seen: Instant,
    /// How far the sound had come when it was looked at last, and when that changed.
    count: (usize, Instant),
}

impl Default for Nodes {
    fn default() -> Self {
        let long_ago = Instant::now().checked_sub(std::time::Duration::from_secs(60)).unwrap_or_else(Instant::now);
        Self { owner: None, effect: None, corner: Vec2::ZERO, zoom: 1.0, fitted: false, chosen: BTreeSet::new(), wire: None, moving: None, frame: None, mouse: None, copied: None, adding: None, typing: None, asking: None, still: Still::default(), key: None, hold: false, held: vec![], seen: long_ago, count: (0, long_ago) }
    }
}

/// Pictures of what the nodes give while nothing plays, worked out aside.
#[derive(Default)]
struct Still {
    of: Option<(Patch, bool)>,
    scope: Option<Arc<Scope>>,
    coming: Option<mpsc::Receiver<Option<Arc<Scope>>>>,
}

impl Still {
    fn get(&mut self, x: &Patch, effect: bool, ctx: &Context) -> Option<Arc<Scope>> {
        if let Some(c) = &self.coming && let Ok(done) = c.try_recv() { (self.scope, self.coming) = (done, None) }
        let same = self.of.as_ref().is_some_and(|(o, e)| *e == effect && o.same_build(x) && o.knobs == x.knobs);
        if !same && self.coming.is_none() {
            self.of = Some((x.clone(), effect));
            let (send, coming) = mpsc::channel();
            let (x, ctx) = (x.clone(), ctx.clone());
            std::thread::spawn(move || {
                let mut library = kanade_engine::Library::new(48000);
                let _ = send.send(kanade_engine::patch::look(&x, effect, 57, 1.2, |f| library.sample(f)).ok());
                ctx.request_repaint();
            });
            self.coming = Some(coming);
        }
        self.scope.clone().filter(|s| s.nodes() == x.parts.len() + 1)
    }
}

/// A value of a node that nothing can be connected to.
enum What {
    Choice(Vec<&'static str>, String),
    /// One of the recorded instruments that are here.
    Set(String),
    Number(f32, Range),
    Whole(u8, u8, u8),
    File(Option<PathBuf>),
    Switch(bool),
}
struct Setting {
    field: &'static str,
    title: &'static str,
    what: What,
}

fn settings(k: &PartKind) -> Vec<Setting> {
    let s = |field, title, what| Setting { field, title, what };
    let v = serde_json::to_value(k).unwrap_or_default();
    let now = |f: &str| v[f].as_str().unwrap_or("").to_owned();
    let waves = || vec!["sine", "triangle", "saw", "square"];
    let time = |x: f32, start| What::Number(x, Range::log(0.0, 10.0, start, write_seconds));
    match k {
        PartKind::Wave { .. } => vec![s("shape", "Shape", What::Choice(waves(), now("shape")))],
        PartKind::Stack { voices, .. } => vec![s("shape", "Shape", What::Choice(waves(), now("shape"))), s("voices", "Waves", What::Whole(*voices, 1, 16))],
        PartKind::Level { attack, release, .. } => vec![s("attack", "Attack", time(*attack, 0.01)), s("release", "Release", time(*release, 0.2))],
        PartKind::Filter { .. } => vec![s("shape", "Keeps", What::Choice(vec!["low", "high", "band"], now("shape")))],
        PartKind::Pipe { .. } => vec![s("shape", "Pipe", What::Choice(vec!["open", "closed"], now("shape")))],
        PartKind::Body { .. } => vec![s("shape", "Wood", What::Choice(vec!["violin", "cello", "guitar", "koto", "harp", "skin"], now("shape")))],
        PartKind::Metal { .. } => vec![s("shape", "Shape", What::Choice(vec!["bar", "bell", "bowl", "plate", "gong", "drum", "tuned", "xylo"], now("shape")))],
        PartKind::Table { table, file, .. } => {
            let mut all = vec![];
            if file.is_none() { all.push(s("table", "Waves", What::Choice(TABLES.to_vec(), if let Table::Named(n) = table { n.clone() } else { "your own".into() }))) }
            all.push(s("file", "File", What::File(file.clone())));
            all
        }
        PartKind::Recording { file, begin, again, .. } => vec![s("file", "File", What::File(Some(file.clone()))), s("begin", "Begins at", time(*begin, 0.0)), s("again", "Again and again", What::Switch(*again))],
        PartKind::Played { set, .. } => vec![s("set", "Plays", What::Set(set.clone()))],
        PartKind::Grains { file, .. } => vec![s("file", "File", What::File(Some(file.clone())))],
        _ => vec![],
    }
}

fn group_color(key: &str) -> Color32 {
    let group = SORTS.iter().find(|s| s.key == key).map_or("Extensions", |s| s.group);
    match group {
        "Tones" => Color32::from_rgb(232, 138, 88),
        "Things that sound" => Color32::from_rgb(112, 188, 132),
        "Recordings" => Color32::from_rgb(92, 158, 222),
        "Change a sound" => Color32::from_rgb(168, 134, 224),
        "Movement" => Color32::from_rgb(226, 186, 88),
        "Calculate" => Color32::from_rgb(150, 160, 172),
        _ => Color32::from_rgb(222, 124, 164),
    }
}
fn title(key: &str) -> &'static str {
    SORTS.iter().find(|s| s.key == key).map_or("Extension", |s| s.title)
}

fn write_slow_hz(v: f32) -> String {
    if v < 20.0 { format!("{v:.2} Hz") } else { write_hz(v) }
}
fn write_short(v: f32) -> String {
    let t = if v.abs() >= 100.0 { format!("{v:.0}") } else if v.abs() >= 10.0 { format!("{v:.1}") } else { format!("{v:.2}") };
    if t.contains('.') { t.trim_end_matches('0').trim_end_matches('.').to_owned() } else { t }
}

/// A socket of a node, with what is there now.
struct Socket {
    name: String,
    title: String,
    about: String,
    range: Range,
    now: Formula,
}

struct Node {
    name: String,
    title: String,
    kind: String,
    color: Color32,
    sockets: Vec<Socket>,
    settings: Vec<Setting>,
    /// What it gives, and how far below its top.
    outs: Vec<(String, f32)>,
    /// Which picture belongs to it.
    screen: Option<usize>,
    knob: Option<kanade_core::Knob>,
    rect: Rect,
}

fn sizes(outs: usize, sockets: usize, settings: usize, screen: bool, knob: bool) -> Vec2 {
    if knob { return vec2(156.0, HEAD + 34.0) }
    vec2(if screen { 194.0 } else { 118.0 }, HEAD + if screen { SCREEN } else { 0.0 } + ROW * (sockets + settings).max(if screen { 0 } else { outs }) as f32 + FOOT)
}

fn nodes(x: &Patch, effect: bool) -> Vec<Node> {
    let mut out = vec![];
    let row = |i: usize| HEAD + 4.0 + ROW * (i as f32 + 0.5);
    let known = Patch::known(effect);
    out.push(Node { name: SOURCE.into(), title: if effect { "The sound that comes in" } else { "The note" }.into(), kind: String::new(), color: Color32::from_rgb(200, 198, 194), sockets: vec![], settings: vec![], outs: known.iter().enumerate().map(|(i, k)| ((*k).to_owned(), row(i))).collect(), screen: None, knob: None, rect: Rect::from_min_size(Pos2::ZERO, sizes(known.len(), 0, 0, false, false)) });
    for k in &x.knobs {
        out.push(Node { name: k.name.clone(), title: k.name.clone(), kind: "knob".into(), color: group_color("knob"), sockets: vec![], settings: vec![], outs: vec![(k.name.clone(), HEAD / 2.0)], screen: None, knob: Some(k.clone()), rect: Rect::from_min_size(Pos2::ZERO, sizes(1, 0, 0, false, true)) });
    }
    for (i, p) in x.parts.iter().enumerate() {
        let sockets: Vec<Socket> = p.kind.sockets().into_iter().map(|s| {
            let write = match s.unit { Unit::Hz => write_slow_hz, Unit::Seconds => write_seconds, Unit::Share => write_part, _ => write_short };
            let (low, high) = if matches!(p.kind, PartKind::Random { .. }) { (0.0, 60.0) } else { (s.low, s.high) };
            let range = if matches!(s.unit, Unit::Hz | Unit::Seconds) { Range::log(low, high, s.empty, write) } else { Range::new(low, high, s.empty, write) };
            let mut t = s.name.to_string();
            if let Some(c) = t.get(..1) { t = c.to_uppercase() + &t[1..] }
            Socket { title: if t == "Hz" { match p.kind { PartKind::Filter { .. } => "Cut at", PartKind::Random { .. } => "Pace", _ => "Pitch" }.into() } else { t }, now: p.kind.input(&s.name).unwrap_or(Formula::Number(s.empty)), name: s.name.into_owned(), about: s.about.into_owned(), range }
        }).collect();
        let settings = settings(&p.kind);
        let mut outs = vec![(p.name.clone(), HEAD / 2.0)];
        if p.kind.stereo() { outs.extend([(format!("{}.left", p.name), HEAD + 12.0), (format!("{}.right", p.name), HEAD + 32.0)]) }
        let kind = if let PartKind::Extension { extension, .. } = &p.kind { extension.clone() } else { title(p.kind.key()).to_owned() };
        let size = sizes(outs.len(), sockets.len(), settings.len(), true, false);
        out.push(Node { name: p.name.clone(), title: p.name.clone(), kind, color: group_color(p.kind.key()), sockets, settings, outs, screen: Some(i), knob: None, rect: Rect::from_min_size(Pos2::ZERO, size) });
    }
    let socket = |name: &str, title: &str, f: &Formula| Socket { name: name.into(), title: title.into(), about: "What is heard".into(), range: Range::new(-1.0, 1.0, 0.0, write_short), now: f.clone() };
    let mut sockets = vec![socket("left", if x.right.is_some() { "Left" } else { "Both sides" }, &x.out)];
    if let Some(r) = &x.right { sockets.push(socket("right", "Right", r)) }
    let mut set = vec![];
    if !effect {
        let r = x.room.unwrap_or(kanade_core::patch::Room { amount: 0.0, ..Default::default() });
        let part = |field, title, v, start| Setting { field, title, what: What::Number(v, Range::new(0.0, 1.0, start, write_part)) };
        set.push(part("room", "Room", r.amount, 0.0));
        if x.room.is_some() { set.extend([Setting { field: "room_seconds", title: "It rings", what: What::Number(r.seconds, Range::log(0.1, 12.0, 1.0, write_seconds)) }, part("room_soft", "How soft", r.soft, 0.45)]) }
    }
    let size = sizes(0, sockets.len(), set.len(), true, false);
    out.push(Node { name: OUT.into(), title: "What you hear".into(), kind: String::new(), color: Color32::from_rgb(200, 198, 194), sockets, settings: set, outs: vec![], screen: Some(x.parts.len()), knob: None, rect: Rect::from_min_size(Pos2::ZERO, size) });
    let size: HashMap<String, [f32; 2]> = out.iter().map(|b| (b.name.clone(), b.rect.size().into())).collect();
    let places = x.arrange(|n| size.get(n).copied().unwrap_or([194.0, 100.0]));
    for b in &mut out { if let Some(p) = places.get(&b.name) { b.rect = Rect::from_min_size(pos2(p[0], p[1]), b.rect.size()) } }
    out
}

/// The patch of a track or an effect, and whether it is an effect.
pub fn patch_of(p: &kanade_core::Project, owner: Id) -> Option<(Patch, bool)> {
    if let Some(e) = p.effects().find(|e| e.id == owner) { return if let EffectKind::Patch(x) = &*e.kind { Some((x.clone(), true)) } else { None } }
    if let Some(Instrument::Patch(x)) = p.track(owner).ok()?.instrument().map(|i| &**i) { Some((x.clone(), false)) } else { None }
}
fn patch_mut(p: &mut kanade_core::Project, owner: Id, f: impl FnOnce(&mut Patch, bool) -> Result<()>) -> Result<()> {
    if p.track(owner).is_err() {
        let e = p.effect_mut(owner)?;
        let EffectKind::Patch(x) = Arc::make_mut(&mut e.kind) else { return fail("This effect is not made of nodes") };
        return f(x, true);
    }
    let Instrument::Patch(x) = p.sound_mut(owner)? else { return fail("This sound is not made of nodes") };
    f(x, false)
}

/// Changes the patch as one step, or as part of a movement. What does not fit together is said and not done.
fn change(app: &mut App, s: &Shown, owner: Id, label: &str, gesture: Option<&str>, f: impl FnOnce(&mut Patch) -> Result<()>) -> bool {
    let run = |p: &mut kanade_core::Project| patch_mut(p, owner, |x, effect| { f(x)?; x.program(effect).map(|_| ()) });
    match gesture { Some(g) => app.drag(s, &format!("nodes {owner} {g}"), label, run), None => app.edit(s, label, run) }.is_some()
}

/// A first sound to begin with.
fn beginning() -> Patch {
    let mut p = Patch { name: "New sound".into(), ..Default::default() };
    let _ = (|| {
        p.add("stack", Some("waves"))?;
        p.add("filter", None)?;
        p.add("envelope", None)?;
        p.add("knob", Some("bright"))?;
        p.set("bright", "low", &json!(100))?;
        p.set("bright", "high", &json!(8000))?;
        p.set("bright", "value", &json!(1800))?;
        p.connect("waves", "filter", "input", Join::Instead)?;
        p.connect("bright", "filter", "hz", Join::Instead)?;
        p.set_formula(OUT, "left", "filter * envelope * velocity".into())
    })();
    p
}

pub fn new_sound() -> Instrument {
    Instrument::Patch(beginning())
}
pub fn new_effect() -> EffectKind {
    let mut p = Patch { name: "New effect".into(), out: "left".into(), right: Some("right".into()), ..Default::default() };
    let _ = p.add("filter", None).and_then(|f| p.connect("input", &f, "input", Join::Instead));
    p.out = "left * 0.5 + filter * 0.5".into();
    p.right = Some("right * 0.5 + filter * 0.5".into());
    EffectKind::Patch(p)
}

/// Shows the nodes of a track's sound, or of an effect.
pub fn open(app: &mut App, s: &Shown, owner: Id) {
    let effect = s.p.track(owner).is_err();
    if !effect { app.choose(s, owner) }
    app.nodes.effect = effect.then_some(owner);
    app.view(s).tab = Some(crate::app::Tab::Nodes);
}

/// Lets go of keys when nobody looks any more.
pub fn tick(app: &mut App) {
    if app.nodes.seen.elapsed().as_secs_f32() > 0.6 { quiet(app) }
}
fn quiet(app: &mut App) {
    app.nodes.key = None;
    for (song, track, key) in std::mem::take(&mut app.nodes.held) { if let Ok(l) = app.studio.live(song) { l.key(track, key, None) } }
}

pub fn keys(app: &mut App, s: &Shown) {
    let hit = |m: Modifiers, k: Key| app.ctx.input_mut(|i| i.consume_key(m, k));
    let (delete, all, twice) = (hit(Modifiers::NONE, Key::Delete) || hit(Modifiers::NONE, Key::Backspace), hit(Modifiers::COMMAND, Key::A), hit(Modifiers::COMMAND, Key::D));
    // The system tells these three in a way of its own.
    let (mut copy, mut cut, mut paste) = (false, false, None);
    app.ctx.input_mut(|i| i.events.retain(|e| { match e { Event::Copy => copy = true, Event::Cut => cut = true, Event::Paste(t) => paste = Some(t.clone()), _ => return true } false }));
    let Some((_, owner)) = app.nodes.owner else { return };
    let Some((x, _)) = patch_of(&s.p, owner) else { return };
    if all { app.nodes.chosen = x.nodes().map(str::to_owned).collect() }
    let chosen: Vec<String> = app.nodes.chosen.iter().filter(|c| x.nodes().any(|b| b == **c)).cloned().collect();
    if let Some(t) = paste { return put(app, s, owner, &t) }
    if chosen.is_empty() { return }
    if copy || cut { take(app, s, owner, &chosen) }
    if delete || cut { remove(app, s, owner, &chosen) } else if twice { double(app, s, owner, &chosen) }
}

fn remove(app: &mut App, s: &Shown, owner: Id, which: &[String]) {
    app.nodes.chosen.clear();
    let label = if let [n] = which { format!("Remove {n}") } else { "Remove nodes".into() };
    change(app, s, owner, &label, None, |x| which.iter().try_for_each(|c| x.remove(c)));
}

/// Where these nodes stand, also those that found their place by themselves.
fn placed(x: &mut Patch, effect: bool) {
    for b in nodes(x, effect) { x.places.entry(b.name).or_insert(b.rect.min.into()); }
}
/// Nodes as text in the clipboard, for this sound or another one.
fn take(app: &mut App, s: &Shown, owner: Id, which: &[String]) {
    let Some((mut x, effect)) = patch_of(&s.p, owner) else { return };
    placed(&mut x, effect);
    let text = json!({ "kanade_nodes": x.piece(which), "from": format!("{}/{owner}", s.id) }).to_string();
    app.ctx.copy_text(text.clone());
    app.nodes.copied = Some(text);
}
/// Puts them where the mouse is, or beside where they were.
fn put(app: &mut App, s: &Shown, owner: Id, text: &str) {
    let found = serde_json::from_str::<Value>(text).ok().and_then(|v| Some((serde_json::from_value::<Patch>(v.get("kanade_nodes")?.clone()).ok()?, v["from"] == format!("{}/{owner}", s.id))));
    let Some((piece, home)) = found.filter(|f| f.0.nodes().next().is_some()) else { return app.toast("There are no nodes in the clipboard. Choose some and press Ctrl+C", true) };
    let mouse = app.nodes.mouse;
    let mut names = BTreeMap::new();
    if change(app, s, owner, "Paste nodes", None, |x| {
        let effect = s.p.track(owner).is_err();
        placed(x, effect);
        let corner = piece.places.values().fold([f32::INFINITY; 2], |a, b| [a[0].min(b[0]), a[1].min(b[1])]);
        let mut by = match mouse { Some(m) if corner[0].is_finite() => [m.x - corner[0], m.y - corner[1]], _ => [30.0, 30.0] };
        // Not exactly on others, or they would not be seen.
        while piece.places.values().any(|a| x.places.values().any(|b| (a[0] + by[0] - b[0]).abs() < 8.0 && (a[1] + by[1] - b[1]).abs() < 8.0)) { by = by.map(|v| v + 30.0) }
        names = x.insert(&piece, by, home, effect);
        Ok(())
    }) { app.nodes.chosen = names.into_values().collect() }
}

/// Copies nodes. What connects them with each other connects the copies too.
fn double(app: &mut App, s: &Shown, owner: Id, which: &[String]) {
    let mut names = BTreeMap::new();
    if change(app, s, owner, "Copy nodes", None, |x| {
        let effect = s.p.track(owner).is_err();
        placed(x, effect);
        names = x.insert(&x.piece(which), [30.0, 30.0], true, effect);
        Ok(())
    }) { app.nodes.chosen = names.into_values().collect() }
}

fn chips(app: &mut App, ui: &Ui, at: &mut f32, y: f32, c: &Track) {
    let mut chip = |app: &mut App, name: &str, effect: Option<Id>| {
        let w = ui.painter().layout_no_wrap(name.to_owned(), FontId::proportional(12.5), Color32::WHITE).size().x.min(150.0) + 22.0;
        let r = Rect::from_min_size(pos2(*at, y - 12.0), vec2(w, 24.0));
        if button(ui, r, ("chip", effect), name, if app.nodes.effect == effect { Kind::On } else { Kind::Plain }, 11.5).clicked() { app.nodes.effect = effect }
        *at += w + 5.0;
    };
    if let Some(i) = c.instrument() { chip(app, if let Instrument::Patch(x) = &**i { &x.name } else { i.kind() }, None) }
    for e in c.effects.iter().filter(|e| matches!(*e.kind, EffectKind::Patch(_))) { chip(app, e.kind.name(), Some(e.id)) }
}

pub fn show(app: &mut App, ui: &mut Ui, rect: Rect, s: &Shown) {
    let t = th();
    let p = ui.painter().clone();
    p.rect_filled(rect, 0.0, t.panel);
    let track = app.view(s).track;
    let Ok(c) = s.p.track(track) else { return };
    app.nodes.seen = Instant::now();
    if app.nodes.effect.is_some_and(|e| !c.effects.iter().any(|x| x.id == e && matches!(*x.kind, EffectKind::Patch(_)))) { app.nodes.effect = None }
    // A shared track has only effects.
    if app.nodes.effect.is_none() && c.instrument().is_none() { app.nodes.effect = c.effects.iter().find(|e| matches!(*e.kind, EffectKind::Patch(_))).map(|e| e.id) }
    let owner = app.nodes.effect.unwrap_or(track);
    if app.nodes.owner != Some((s.id, owner)) {
        quiet(app);
        let kept = std::mem::take(&mut app.nodes);
        app.nodes = Nodes { owner: Some((s.id, owner)), effect: kept.effect, copied: kept.copied, hold: kept.hold, seen: kept.seen, ..Default::default() };
    }

    let bar = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + 40.0));
    let y = bar.center().y;
    flat(&p, Rect::from_center_size(pos2(bar.left() + 18.0, y), Vec2::splat(9.0)), 2.5, col(c.color));
    let name = label(&p, &c.name, pos2(bar.left() + 30.0, y), Align2::LEFT_CENTER, 14.0, true, t.text, 160.0);
    let mut at = name.right() + 14.0;
    chips(app, ui, &mut at, y, c);
    if button(ui, Rect::from_min_size(pos2(at, y - 12.0), vec2(74.0, 24.0)), "new effect", "+ Effect", Kind::Ghost, 11.5).on_hover_text("A new effect for this track, made of nodes").clicked() {
        let made = app.edit(s, "Add an effect made of nodes", |p| p.add_effect(track, new_effect(), None));
        if made.is_some() { app.nodes.effect = made }
    }

    let Some((x, effect)) = patch_of(&s.p, owner) else { return beginning_here(app, ui, rect, c, s) };
    let list = nodes(&x, effect);
    let strip = if effect { 26.0 } else { 44.0 };
    let canvas = Rect::from_min_max(pos2(rect.left(), bar.bottom()), pos2(rect.right(), rect.bottom() - strip));

    // --- what can be done with all of it
    let mut right = bar.right() - 10.0;
    let mut tool = |w: f32, id: &str, text: &str, kind: Kind, about: &str| {
        right -= w;
        let r = button(ui, Rect::from_min_size(pos2(right, y - 12.0), vec2(w - 5.0, 24.0)), id, text, kind, 12.0).on_hover_text(about);
        r.clicked()
    };
    let add = tool(74.0, "add", "+ Node", Kind::Accent, "Adds a node. A double click on the canvas does the same");
    let tidy = tool(78.0, "tidy", "Arrange", Kind::Plain, "Gives every node a place by itself");
    let fit = tool(70.0, "fit", "Show all", Kind::Plain, "Shows all nodes");
    let text = tool(70.0, "text", "As text", Kind::Plain, "The same sound as text, to read, copy or change");
    let keep = tool(60.0, "keep", "Keep...", Kind::Plain, "Keeps this sound in your own collection, for other songs");
    let twice = !effect && rect.width() > 900.0 && tool(82.0, "twice", "Duplicate", Kind::Plain, "A second track with the same sound, to change without touching this one");
    if twice { crate::timeline::copy_track(app, s, track, false); }
    if text { crate::scripts::write(app, owner, &x) }
    if keep { app.browser.keep_sound(&x, effect) }
    if tidy { change(app, s, owner, "Arrange the nodes", None, |x| { x.places.clear(); Ok(()) }); app.nodes.fitted = false }
    if fit { app.nodes.fitted = false }
    if add { app.nodes.adding = Some((canvas.center() - vec2(110.0, 160.0), None, String::new(), true)) }

    let mut inner = ui.new_child(UiBuilder::new().max_rect(canvas).id_salt("canvas"));
    inner.set_clip_rect(canvas.intersect(ui.clip_rect()));
    draw(app, &mut inner, canvas, s, owner, &x, effect, list);
    chosen_bar(app, &mut inner, canvas, s, owner, &x);
    adding(app, ui, canvas, s, owner, &x, effect);
    asking(app, ui, s, owner);
    typing(app, ui, canvas, s, owner, &x, effect);

    let foot = Rect::from_min_max(pos2(rect.left(), canvas.bottom()), rect.max);
    p.rect_filled(foot, 0.0, t.panel);
    p.hline(foot.x_range(), foot.top(), Stroke::new(1.0, t.line));
    if effect { label(&p, "Play the song to hear the effect. Each node shows what comes out of it", foot.left_center() + vec2(14.0, 0.0), Align2::LEFT_CENTER, 11.5, false, t.dim, foot.width() - 20.0); } else { piano(app, ui, foot, s, track, col(c.color)) }
}

/// What can be done with the nodes that are chosen, and with those that were copied.
fn chosen_bar(app: &mut App, ui: &mut Ui, canvas: Rect, s: &Shown, owner: Id, x: &Patch) {
    let t = th();
    let chosen: Vec<String> = app.nodes.chosen.iter().filter(|c| x.nodes().any(|b| b == **c)).cloned().collect();
    let many = chosen.len() > 1 && app.nodes.frame.is_none();
    let paste = app.nodes.copied.is_some();
    if !many && !paste {
        if canvas.width() > 640.0 { label(ui.painter(), "Drag to choose several. Drag with the right button to look around", canvas.left_bottom() + vec2(14.0, -13.0), Align2::LEFT_CENTER, 11.0, false, t.faint, 500.0); }
        return;
    }
    let list: &[(&str, &str, f32)] = if many { &[("Copy", "Ctrl+C. Paste them here or into another sound", 58.0), ("Paste", "Ctrl+V puts them where the mouse is", 58.0), ("Duplicate", "Ctrl+D", 78.0), ("Remove", "Delete", 66.0)] } else { &[("Paste", "Ctrl+V puts them where the mouse is", 58.0)] };
    let list: Vec<_> = list.iter().filter(|x| x.0 != "Paste" || paste).collect();
    let head = if many { 74.0 } else { 0.0 };
    let r = Rect::from_min_size(canvas.min + vec2(12.0, 10.0), vec2(list.iter().map(|x| x.2 + 4.0).sum::<f32>() + head + 8.0, 32.0));
    ui.interact(r, ui.scope_id().with("chosen"), Sense::click_and_drag());
    plate(ui.painter(), r, 8.0, lift(t.raised, 6), t.raised, Some(t.line));
    if many { label(ui.painter(), &format!("{} nodes", chosen.len()), r.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, 12.0, true, t.text, head); }
    let mut at = r.left() + head + 6.0;
    for (name, about, w) in list {
        if button(ui, Rect::from_min_size(pos2(at, r.center().y - 12.0), vec2(*w, 24.0)), ("chosen", *name), name, Kind::Plain, 11.5).on_hover_text(*about).clicked() {
            match *name {
                "Copy" => take(app, s, owner, &chosen),
                "Paste" => { app.nodes.mouse = None; if let Some(t) = app.nodes.copied.clone() { put(app, s, owner, &t) } }
                "Duplicate" => double(app, s, owner, &chosen),
                _ => remove(app, s, owner, &chosen),
            }
        }
        at += w + 4.0;
    }
}

fn beginning_here(app: &mut App, ui: &mut Ui, rect: Rect, c: &Track, s: &Shown) {
    let t = th();
    let p = ui.painter().clone();
    let at = rect.center() - vec2(0.0, 30.0);
    label(&p, "Build a sound from nodes and wires", at, Align2::CENTER_CENTER, 17.0, true, t.text, rect.width() - 30.0);
    label(&p, "Tones, strings, pipes, bells and recordings, filters and movements: put together the way you like, and heard at once", at + vec2(0.0, 24.0), Align2::CENTER_CENTER, 12.5, false, t.dim, rect.width() - 30.0);
    let mut all: Vec<(&str, &str, u8)> = vec![];
    if let Some(i) = c.instrument() {
        if let Instrument::Synth(_) = **i { all.push(("Turn this synth into nodes", "It sounds the same, and shows how it is made", 0)) }
        all.push(("New sound for this track", "Takes the place of its instrument. The notes stay", 1));
    }
    all.push(("New track with a new sound", "", 2));
    let w = 206.0;
    let mut x = at.x - all.len() as f32 * w / 2.0;
    for (text, about, what) in all {
        let r = Rect::from_min_size(pos2(x + 5.0, at.y + 48.0), vec2(w - 10.0, 32.0));
        if button(ui, r, what, text, if x < at.x - (w * 1.4) || what == 0 { Kind::Accent } else { Kind::Plain }, 12.5).on_hover_text(about).clicked() {
            match what {
                2 => { crate::sound::add(app, s, "New sound", new_sound()); app.view(s).tab = Some(crate::app::Tab::Nodes) }
                _ => { app.edit(s, if what == 0 { "Turn the synth into nodes" } else { "A new sound from nodes" }, |p| {
                    let name = p.track(c.id)?.name.clone();
                    let i = p.sound_mut(c.id)?;
                    *i = match i { Instrument::Synth(x) if what == 0 => Instrument::Patch(x.nodes(&name)), _ => new_sound() };
                    Ok(())
                }); }
            }
        }
        x += w;
    }
}

/// Keys to try the sound. With "Hold" they go on, so that both hands are free for the nodes.
fn piano(app: &mut App, ui: &mut Ui, r: Rect, s: &Shown, track: Id, color: Color32) {
    let t = th();
    let p = ui.painter().clone();
    let hold = Rect::from_min_size(r.min + vec2(10.0, 11.0), vec2(64.0, 24.0));
    if switch(ui, hold, "hold", "Hold", app.nodes.hold, t.accent).on_hover_text("Keys go on sounding until they are pressed again, while you change the nodes").clicked() {
        app.nodes.hold = !app.nodes.hold;
        if !app.nodes.hold { quiet(app) }
    }
    let r = Rect::from_min_max(pos2(hold.right() + 10.0, r.top() + 5.0), r.max - vec2(10.0, 5.0));
    let whites: Vec<u8> = (36..=96).filter(|k| !matches!(k % 12, 1 | 3 | 6 | 8 | 10)).collect();
    // Only as many as stay wide enough to hit.
    let count = whites.len().min((r.width() / 15.0) as usize).max(8);
    let from = (whites.len() - count) / 2;
    let whites = &whites[from..from + count];
    let w = r.width() / count as f32;
    let spot = |k: u8| {
        let i = whites.iter().rposition(|x| *x <= k).unwrap_or(0) as f32;
        if whites.contains(&k) { Rect::from_min_size(pos2(r.left() + i * w, r.top()), vec2(w - 1.0, r.height())) } else { Rect::from_min_size(pos2(r.left() + (i + 0.68) * w, r.top()), vec2(w * 0.64, r.height() * 0.6)) }
    };
    let all: Vec<u8> = (whites[0]..=whites[count - 1]).collect();
    let i = ui.interact(r, ui.scope_id().with("piano"), Sense::click_and_drag());
    let over = i.interact_pointer_pos().filter(|_| i.is_pointer_button_down_on()).and_then(|q| all.iter().copied().filter(|k| !whites.contains(k)).chain(whites.iter().copied()).find(|k| spot(*k).contains(q)));
    if over != app.nodes.key {
        if !app.nodes.hold {
            if let Some(k) = app.nodes.key { app.nodes.held.retain(|h| h.2 != k); s.live.key(track, k, None) }
            if let Some(k) = over { app.nodes.held.push((s.id, track, k)); s.live.key(track, k, Some(0.8)) }
        } else if let Some(k) = over {
            if app.nodes.held.iter().any(|h| h.2 == k) { app.nodes.held.retain(|h| h.2 != k); s.live.key(track, k, None) }
            else { app.nodes.held.push((s.id, track, k)); s.live.key(track, k, Some(0.8)) }
        }
        app.nodes.key = over;
        app.ctx.request_repaint();
    }
    for dark in [false, true] {
        for k in all.iter().copied().filter(|k| whites.contains(k) != dark) {
            let on = app.nodes.held.iter().any(|h| h.2 == k);
            flat(&p, spot(k), 2.0, if on { color } else if dark { Color32::from_rgb(34, 33, 36) } else { Color32::from_rgb(206, 203, 198) });
            if k % 12 == 0 && w > 13.0 { label(&p, note_name(k, false), spot(k).center_bottom() - vec2(0.0, 7.0), Align2::CENTER_CENTER, 8.5, false, Color32::from_rgb(90, 88, 86), w); }
        }
    }
}

fn rows_from(b: &Node) -> f32 {
    b.rect.top() + HEAD + if b.screen.is_some() { SCREEN } else { 4.0 }
}
fn socket_at(b: &Node, name: &str) -> Option<Pos2> {
    let i = b.sockets.iter().position(|s| s.name == name)?;
    Some(pos2(b.rect.left(), rows_from(b) + (b.settings.len() + i) as f32 * ROW + ROW / 2.0))
}

fn bend(a: Pos2, b: Pos2) -> [Pos2; 4] {
    let far = ((b.x - a.x).abs() * 0.5).clamp(24.0, 160.0).max(if b.x < a.x { 70.0 } else { 0.0 });
    [a, a + vec2(far, 0.0), b - vec2(far, 0.0), b]
}
fn near(points: [Pos2; 4], q: Pos2) -> f32 {
    let c = CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, Stroke::NONE);
    (0..=24).map(|i| c.sample(i as f32 / 24.0)).collect::<Vec<_>>().windows(2).map(|w| {
        let (a, d) = (w[0], w[1] - w[0]);
        let t = ((q - a).dot(d) / d.length_sq().max(1e-6)).clamp(0.0, 1.0);
        (a + d * t - q).length()
    }).fold(f32::INFINITY, f32::min)
}

/// What a node gives, drawn small.
fn screen(p: &Painter, r: Rect, x: &Trace, color: Color32, live: bool) {
    let t = th();
    flat(p, r, 4.0, t.well);
    let r = r.shrink2(vec2(3.0, 5.0));
    let ink = if live { color } else { mix(color, t.well, 0.35) };
    if x.close.is_empty() { return }
    let (low, high) = x.range();
    if x.slow() {
        // The last seconds, with nothing at the bottom or in the middle.
        let (low, high) = (low.min(0.0), high.max(0.0).max(low.min(0.0) + 1e-6));
        let y = |v: f32| r.bottom() - (v - low) / (high - low) * r.height();
        if low < 0.0 { p.hline(r.x_range(), y(0.0), Stroke::new(1.0, alpha(t.line, 120))); }
        let n = x.far.len().max(90) as f32;
        let points: Vec<Pos2> = x.far.iter().enumerate().map(|(i, v)| pos2(r.right() - (x.far.len() - 1 - i) as f32 / n * r.width(), y((v.0 + v.1) * 0.5))).collect();
        p.line(points, Stroke::new(1.5, ink));
        return;
    }
    // A few rounds of the wave, always beginning at the same place in it.
    let c = &x.close;
    let middle = (c.iter().fold(f32::INFINITY, |a, b| a.min(*b)) + c.iter().fold(f32::NEG_INFINITY, |a, b| a.max(*b))) * 0.5;
    let top = c.iter().map(|v| (v - middle).abs()).fold(1e-6, f32::max);
    let mut rising = vec![];
    let mut below = false;
    for (i, v) in c.iter().enumerate() {
        if *v - middle < -top * 0.25 { below = true }
        if below && *v >= middle { rising.push(i); below = false }
    }
    let round = if rising.len() > 1 { (rising[rising.len() - 1] - rising[0]) / (rising.len() - 1) } else { c.len() };
    let want = (round * 3).clamp(160, c.len());
    let from = rising.iter().copied().filter(|i| i + want <= c.len()).next_back().unwrap_or(c.len() - want);
    let high = c.iter().map(|v| v.abs()).fold(1e-6, f32::max);
    // Very quiet ones stay visibly smaller.
    let scale = r.height() * 0.5 / high * (high * 30.0).min(1.0);
    let step = (want as f32 / (r.width() * 1.5).max(1.0)).max(1.0);
    let points: Vec<Pos2> = (0..(want as f32 / step) as usize).map(|i| { let k = from + (i as f32 * step) as usize; pos2(r.left() + i as f32 * step / want as f32 * r.width(), r.center().y - c[k.min(c.len() - 1)] * scale) }).collect();
    p.line(points, Stroke::new(1.3, ink));
}

#[expect(clippy::too_many_arguments)]
fn draw(app: &mut App, ui: &mut Ui, canvas: Rect, s: &Shown, owner_: Id, x: &Patch, effect: bool, mut list: Vec<Node>) {
    let t = th();
    let p = ui.painter().clone();
    p.rect_filled(canvas, 0.0, t.bg);
    if !app.nodes.fitted {
        let all = list.iter().map(|b| b.rect).reduce(|a, b| a.union(b)).unwrap_or(Rect::ZERO).expand(18.0);
        app.nodes.zoom = (canvas.width() / all.width()).min(canvas.height() / all.height()).clamp(0.3, 1.0);
        app.nodes.corner = all.center().to_vec2() - canvas.size() / 2.0 / app.nodes.zoom;
        app.nodes.fitted = true;
    }
    let back = ui.interact(canvas, ui.scope_id().with("back"), Sense::click_and_drag());
    // --- moving around
    let mouse = ui.input(|i| i.pointer.hover_pos()).filter(|q| canvas.contains(*q) && back.contains_pointer() | ui.rect_contains_pointer(canvas));
    if let Some(q) = mouse {
        let turn = wheel(ui).y;
        if turn != 0.0 && !Popup::is_any_open(ui.ctx()) && app.nodes.adding.is_none() {
            let old = app.nodes.zoom;
            app.nodes.zoom = (old * 1.12f32.powf(turn.clamp(-3.0, 3.0))).clamp(0.25, 2.0);
            app.nodes.corner += (q - canvas.min) * (1.0 / old - 1.0 / app.nodes.zoom);
        }
        if ui.input(|i| i.pointer.any_pressed()) { app.focus = Focus::Nodes }
    }
    let z = app.nodes.zoom;
    if back.dragged_by(PointerButton::Secondary) || ui.input(|i| i.pointer.middle_down()) && mouse.is_some() { app.nodes.corner -= ui.input(|i| i.pointer.delta()) / z }
    let corner = app.nodes.corner;
    let to = |q: Pos2| canvas.min + (q.to_vec2() - corner) * z;
    let from = |q: Pos2| ((q - canvas.min) / z + corner).to_pos2();
    app.nodes.mouse = mouse.map(from);
    // --- dots, to see that something moves
    let gap = 24.0 * z * if z < 0.5 { 2.0 } else { 1.0 };
    let off = vec2((corner.x * z).rem_euclid(gap), (corner.y * z).rem_euclid(gap));
    let mut m = Mesh::default();
    let ink = lift(t.bg, 14);
    let mut gy = canvas.top() - off.y;
    while gy < canvas.bottom() { let mut gx = canvas.left() - off.x; while gx < canvas.right() { m.add_colored_rect(Rect::from_min_size(pos2(gx, gy), Vec2::splat(1.5)), ink); gx += gap } gy += gap }
    p.add(Shape::mesh(m));

    if let Some(d) = app.nodes.moving { for b in list.iter_mut().filter(|b| app.nodes.chosen.contains(&b.name)) { b.rect = b.rect.translate(d) } }
    for b in &mut list { b.rect = Rect::from_min_max(to(b.rect.min), to(b.rect.max)) }
    // From here on everything is where it is drawn; what lies inside a node is still in its own measure.
    let out_at = |b: &Node, n: &str| b.outs.iter().find(|o| o.0 == n).or(b.outs.first()).map(|o| pos2(b.rect.right(), b.rect.top() + o.1 * z));
    let rows = |b: &Node| b.rect.top() + (HEAD + if b.screen.is_some() { SCREEN } else { 4.0 }) * z;
    let row = |b: &Node, i: usize| Rect::from_min_size(pos2(b.rect.left(), rows(b) + i as f32 * ROW * z), vec2(b.rect.width(), ROW * z));
    let socket_at = |b: &Node, n: &str| b.sockets.iter().position(|s| s.name == n).map(|i| row(b, b.settings.len() + i).left_center());

    // --- wires
    let wires = x.wires();
    let mut over = None;
    if let Some(q) = ui.input(|i| i.pointer.hover_pos()).filter(|_| back.hovered() && app.nodes.wire.is_none()) {
        over = wires.iter().filter_map(|w| {
            let (a, b) = (list.iter().find(|b| b.name == owner(&w.from))?, list.iter().find(|b| b.name == w.to)?);
            Some((near(bend(out_at(a, &w.from)?, socket_at(b, &w.socket)?), q), w))
        }).filter(|n| n.0 < 7.0).min_by(|a, b| a.0.total_cmp(&b.0)).map(|n| n.1.clone());
    }
    for w in &wires {
        let (Some(a), Some(b)) = (list.iter().find(|b| b.name == owner(&w.from)), list.iter().find(|b| b.name == w.to)) else { continue };
        let (Some(from), Some(to)) = (out_at(a, &w.from), socket_at(b, &w.socket)) else { continue };
        if app.nodes.wire.as_ref().is_some_and(|(f, t)| *f == w.from && t.as_ref().is_some_and(|t| t.0 == w.to && t.1 == w.socket)) { continue }
        let hot = over.as_ref() == Some(w) || app.nodes.chosen.contains(&a.name) || app.nodes.chosen.contains(&b.name);
        p.add(CubicBezierShape::from_points_stroke(bend(from, to), false, Color32::TRANSPARENT, Stroke::new(if hot { 2.6 } else { 1.8 } * z.sqrt(), if hot { a.color } else { mix(a.color, t.bg, 0.45) })));
    }
    if let Some(w) = &over {
        let r = back.clone().on_hover_cursor(CursorIcon::PointingHand);
        if app.nodes.adding.is_none() && !Popup::is_any_open(ui.ctx()) { r.clone().on_hover_text_at_pointer("Right-click takes this wire away"); }
        if r.secondary_clicked() { let w = w.clone(); change(app, s, owner_, "Take a wire away", None, |x| x.cut(&w.from, &w.to, &w.socket)); }
    }
    if back.clicked() { app.nodes.chosen.clear(); app.nodes.adding = None; app.nodes.asking = None }
    let click = ui.input(|i| i.pointer.interact_pos());
    if let Some(q) = click && (back.double_clicked() || back.secondary_clicked() && over.is_none()) { app.nodes.adding = Some((q, None, String::new(), true)) }
    // --- a frame around several
    if back.drag_started_by(PointerButton::Primary) && let Some(q) = ui.input(|i| i.pointer.press_origin()) {
        let more = ui.input(|i| i.modifiers.shift || i.modifiers.command);
        app.nodes.frame = Some((q, if more { app.nodes.chosen.clone() } else { BTreeSet::new() }));
        (app.nodes.adding, app.nodes.asking) = (None, None);
    }
    if let (Some((a, before)), Some(b)) = (app.nodes.frame.clone(), ui.input(|i| i.pointer.latest_pos())) {
        let f = Rect::from_two_pos(a, b);
        p.rect(f, 2.0, alpha(t.accent, 24), Stroke::new(1.0, t.accent), StrokeKind::Inside);
        app.nodes.chosen = list.iter().filter(|b| b.rect.intersects(f)).map(|b| b.name.clone()).chain(before).collect();
        if back.drag_stopped() || !ui.input(|i| i.pointer.any_down()) { app.nodes.frame = None }
    }

    // --- what they give
    let live = s.status.scopes.iter().find(|x| x.0 == owner_).map(|x| x.1.clone()).filter(|l| l.nodes() == x.parts.len() + 1);
    if let Some(l) = &live {
        l.want();
        if l.count() != app.nodes.count.0 { app.nodes.count = (l.count(), Instant::now()) }
    }
    let playing = live.is_some() && app.nodes.count.1.elapsed().as_secs_f32() < 0.35;
    let still = app.nodes.still.get(x, effect, ui.ctx());
    let scope = if playing { live } else { still };
    if playing { ui.ctx().request_repaint() }

    // --- nodes, the chosen ones on top
    let mut order: Vec<usize> = (0..list.len()).collect();
    order.sort_by_key(|i| app.nodes.chosen.contains(&list[*i].name));
    let mut dropped: Option<(String, String)> = None;
    let pointer = ui.input(|i| i.pointer.latest_pos());
    let gift = ui.rect_contains_pointer(canvas).then(|| DragAndDrop::payload::<Gift>(ui.ctx())).flatten().filter(|g| matches!(**g, Gift::Sound(_)));
    let mut gift_to = None;
    let own = |n: &str| n == SOURCE || n == OUT;
    for i in order {
        let b = &list[i];
        if !b.rect.expand(14.0).intersects(canvas) { continue }
        let id = ui.scope_id().with(("node", &b.name));
        let on = app.nodes.chosen.contains(&b.name);
        let r = ui.interact(b.rect, id, Sense::click_and_drag());
        shadow(&p, b.rect, 8.0 * z, (12.0 * z) as u8, 3, 90);
        plate(&p, b.rect, 8.0 * z, lift(t.raised, 3), lift(t.raised, -5), Some(if on { t.accent } else if r.hovered() { lift(t.line, 18) } else { t.line }));
        let head = Rect::from_min_size(b.rect.min, vec2(b.rect.width(), HEAD * z));
        flat(&p, Rect::from_center_size(head.left_center() + vec2(13.0, 0.0) * z, Vec2::splat(8.0 * z)), 2.5 * z, b.color);
        let far = z < 0.42;
        let used = label(&p, &b.title, head.left_center() + vec2(23.0, 0.0) * z, Align2::LEFT_CENTER, 12.5 * z, true, t.text, head.width() - 40.0 * z);
        let room = head.right() - 14.0 * z - used.right() - 8.0 * z;
        if room > 24.0 * z && !far && b.kind.to_lowercase() != b.name { label(&p, &b.kind, head.right_center() - vec2(13.0 * z, 0.0), Align2::RIGHT_CENTER, 10.0 * z, false, t.faint, room); }
        // --- choosing and moving
        if r.clicked() || r.drag_started() {
            if ui.input(|i| i.modifiers.shift || i.modifiers.command) && r.clicked() { if !app.nodes.chosen.remove(&b.name) { app.nodes.chosen.insert(b.name.clone()); } }
            else if !on || r.clicked() { app.nodes.chosen = [b.name.clone()].into() }
            app.nodes.adding = None;
        }
        if r.dragged_by(PointerButton::Primary) { *app.nodes.moving.get_or_insert(Vec2::ZERO) += r.drag_delta() / z }
        if r.drag_stopped() && let Some(d) = app.nodes.moving.take() {
            let (places, chosen) = (nodes(x, effect), app.nodes.chosen.clone());
            change(app, s, owner_, "Move nodes", None, |x| {
                // All get a place now, so that nothing else moves.
                for b in places { let by = if chosen.contains(&b.name) { d } else { Vec2::ZERO }; x.places.insert(b.name, [(b.rect.left() + by.x).round(), (b.rect.top() + by.y).round()]); }
                Ok(())
            });
        }
        if r.double_clicked() && !own(&b.name) && click.is_some_and(|q| head.contains(q)) { app.nodes.typing = Some((b.name.clone(), None, b.name.clone(), true)) }
        if !own(&b.name) {
            Popup::context_menu(&r).width(180.0).show(|ui| {
                if ui.button("Rename...").clicked() { app.nodes.typing = Some((b.name.clone(), None, b.name.clone(), true)); ui.close() }
                // Those that are chosen, if this is one of them.
                let all: Vec<String> = if on { app.nodes.chosen.iter().filter(|n| !own(n)).cloned().collect() } else { vec![b.name.clone()] };
                let what = |t: &str| if all.len() > 1 { format!("{t} {} nodes", all.len()) } else { t.to_owned() };
                if ui.add(Button::new(what("Copy")).shortcut_text("Ctrl+C")).clicked() { take(app, s, owner_, &all); ui.close() }
                if ui.add(Button::new(what("Duplicate")).shortcut_text("Ctrl+D")).clicked() { double(app, s, owner_, &all); ui.close() }
                if ui.add(Button::new(what("Remove")).shortcut_text("Del")).clicked() { remove(app, s, owner_, &all); ui.close() }
                if let Some(k) = &b.knob {
                    ui.separator();
                    for (what, mut v) in [("low", k.low), ("high", k.high)] {
                        ui.horizontal(|ui| {
                            ui.label(if what == "low" { "Goes from" } else { "to" });
                            if ui.add(DragValue::new(&mut v).speed(0.01).max_decimals(3)).changed() { let n = b.name.clone(); change(app, s, owner_, "Change a knob", Some(what), |x| x.set(&n, what, &json!(v))); }
                        });
                    }
                }
            });
        }

        // --- what comes out of it
        if let Some(k) = b.screen {
            let q = Rect::from_min_max(pos2(b.rect.left() + 9.0 * z, head.bottom()), pos2(b.rect.right() - 9.0 * z - if b.outs.len() > 1 { 9.0 * z } else { 0.0 }, head.bottom() + (SCREEN - 5.0) * z));
            screen(&p, q, &scope.as_ref().map(|x| x.read(k)).unwrap_or_default(), b.color, playing);
        }
        if let Some(k) = &b.knob {
            let q = Rect::from_min_max(pos2(b.rect.left() + 10.0 * z, head.bottom() + 3.0 * z), pos2(b.rect.right() - 10.0 * z, head.bottom() + 25.0 * z));
            let range = Range::new(k.low, k.high, k.value, write_short);
            let mut v = k.value;
            if value(ui, q, id.with("turn"), &mut v, &range, b.color, z, None).1 { let n = b.name.clone(); change(app, s, owner_, &format!("Turn {n}"), Some(&n), |x| x.turn(&n, v)); }
        }
        // --- what it is set to
        for (j, set) in b.settings.iter().enumerate() {
            let q = row(b, j).shrink2(vec2(9.0, 1.5) * z);
            if far { continue }
            setting(app, ui, q, id.with(set.field), b, set, z, s, owner_);
        }
        // --- what goes into it
        for (j, k) in b.sockets.iter().enumerate() {
            let q = row(b, b.settings.len() + j);
            let at = q.left_center();
            let wired = !k.now.names().is_empty();
            let source = k.now.names().first().and_then(|n| list.iter().find(|b| b.name == owner(n))).map(|b| b.color);
            let hot = app.nodes.wire.is_some() && pointer.is_some_and(|m| q.expand2(vec2(12.0, 0.0)).contains(m));
            if hot { flat(&p, q.shrink2(vec2(4.0, 1.0) * z), 4.0, alpha(t.accent, 40)); dropped = Some((b.name.clone(), k.name.clone())) }
            if !far {
                let w = label(&p, &k.title, at + vec2(11.0 * z, 0.0), Align2::LEFT_CENTER, 11.0 * z, false, if wired || hot { t.text } else { t.dim }, q.width() * 0.5).width();
                let v = Rect::from_min_max(pos2(at.x + (18.0 * z + w).max(66.0 * z), q.top() + 2.0 * z), pos2(q.right() - 9.0 * z, q.bottom() - 2.0 * z));
                let vid = id.with(("in", &k.name));
                let mut click = false;
                if let Formula::Number(n) = k.now {
                    let mut n = n;
                    let (r, moved) = value(ui, v, vid, &mut n, &k.range, b.color, z, Some(&k.about));
                    click = r.clicked();
                    if moved { let (b, k) = (b.name.clone(), k.name.clone()); change(app, s, owner_, &format!("Change {b}"), Some(&format!("{b} {k}")), |x| x.set_formula(&b, &k, Formula::Number(n))); }
                } else {
                    let r = ui.interact(v, vid, Sense::click()).on_hover_text(format!("{}\n{}\nClick to change the calculation", k.about, k.now.text())).on_hover_cursor(CursorIcon::Text);
                    flat(&p, v, 4.0 * z, if r.hovered() { lift(t.well, 10) } else { t.well });
                    label(&p, k.now.text(), v.left_center() + vec2(6.0 * z, 0.0), Align2::LEFT_CENTER, 10.5 * z, false, source.unwrap_or(t.dim), v.width() - 10.0 * z);
                    click |= r.clicked();
                }
                if click { app.nodes.typing = Some((b.name.clone(), Some(k.name.clone()), k.now.text(), true)) }
            }
            // A wire can be pulled out of its socket.
            let d = ui.interact(Rect::from_center_size(at, Vec2::splat(18.0 * z.max(0.6))), id.with(("dot", &k.name)), Sense::click_and_drag());
            if d.drag_started() && let Some(n) = k.now.names().last() { app.nodes.wire = Some((n.clone(), Some((b.name.clone(), k.name.clone())))) }
            let big = if d.hovered() || hot { 6.5 } else { 4.8 } * z;
            p.circle(at, big, if wired { source.unwrap_or(t.dim) } else { t.well }, Stroke::new(1.5 * z.sqrt(), if wired { t.raised } else { t.faint }));
        }
        // --- what it gives
        for (j, (n, _)) in b.outs.iter().enumerate() {
            let Some(at) = out_at(b, n) else { continue };
            if own(&b.name) && !far { label(&p, n, at - vec2(12.0 * z, 0.0), Align2::RIGHT_CENTER, 11.0 * z, false, t.dim, b.rect.width() - 20.0 * z); }
            let side = n.rsplit_once('.').map(|s| s.1);
            if let (Some(side), false) = (side, far) { label(&p, side.get(..1).unwrap_or("").to_uppercase(), at - vec2(8.0 * z, 0.0), Align2::RIGHT_CENTER, 8.5 * z, true, t.faint, 12.0 * z); }
            let d = ui.interact(Rect::from_center_size(at, Vec2::splat(18.0 * z.max(0.6))), id.with(("out", j)), Sense::click_and_drag()).on_hover_text(match side { Some(x) => format!("Its {x} side: {n}"), None => format!("Draw a wire from {n} to where it is needed") }).on_hover_cursor(CursorIcon::Crosshair);
            if d.drag_started() { app.nodes.wire = Some((n.clone(), None)) }
            p.circle(at, if d.hovered() { 6.5 } else { 4.8 } * z * if side.is_some() { 0.8 } else { 1.0 }, b.color, Stroke::new(1.5 * z.sqrt(), t.raised));
        }
        if gift.is_some() && pointer.is_some_and(|m| b.rect.contains(m)) && b.settings.iter().any(|s| s.field == "file") { p.rect_stroke(b.rect, 8.0 * z, Stroke::new(2.0, t.accent), StrokeKind::Inside); gift_to = Some(b.name.clone()) }
    }

    // --- the wire in the hand
    if let (Some((from_, taken)), Some(q)) = (app.nodes.wire.clone(), pointer) {
        if let Some((a, c)) = list.iter().find(|b| b.name == owner(&from_)).and_then(|b| Some((out_at(b, &from_)?, b.color))) {
            p.add(CubicBezierShape::from_points_stroke(bend(a, q), false, Color32::TRANSPARENT, Stroke::new(2.4, c)));
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            app.nodes.wire = None;
            match (dropped, taken) {
                (Some(to), Some(was)) if to == was => {}
                (Some(to), was) => {
                    if let Some((b, k)) = &was { let (b, k, f) = (b.clone(), k.clone(), from_.clone()); change(app, s, owner_, "Move a wire", None, |x| x.cut(&f, &b, &k)); }
                    let there = x.formula(&to.0, &to.1).is_some_and(|f| !f.names().is_empty());
                    if there { app.nodes.asking = Some((from_, to.0, to.1, q)) } else { change(app, s, owner_, "Connect nodes", None, |x| x.connect(&from_, &to.0, &to.1, Join::Instead)); }
                }
                (None, Some((b, k))) => { change(app, s, owner_, "Take a wire away", None, |x| x.cut(&from_, &b, &k)); }
                // Dropped where nothing is: a new node is meant.
                (None, None) => if back.contains_pointer() { app.nodes.adding = Some((q, Some(from_), String::new(), true)) },
            }
        }
        ui.ctx().request_repaint();
    }
    // --- a sound from the browser
    if let (Some(g), true) = (gift, ui.input(|i| i.pointer.any_released())) && let Gift::Sound(f) = (*g).clone() {
        DragAndDrop::clear_payload(ui.ctx());
        let (path, at) = (json!(f), pointer.map(from).unwrap_or_default());
        match gift_to {
            Some(b) => { change(app, s, owner_, "Choose a recording", None, |x| x.set(&b, "file", &path)); }
            None => add(app, s, owner_, x, effect, "recording", at, None, Some(path)),
        }
    }
}

/// A number to move with the mouse, sideways. Gives back whether it was moved.
#[expect(clippy::too_many_arguments)]
fn value(ui: &Ui, r: Rect, id: Id_, v: &mut f32, range: &Range, color: Color32, z: f32, about: Option<&str>) -> (Response, bool) {
    let t = th();
    let mut q = ui.interact(r, id, Sense::click_and_drag()).on_hover_cursor(CursorIcon::ResizeHorizontal);
    if let Some(a) = about { q = q.on_hover_text(format!("{a}\nDrag it sideways, click to type a number or a calculation, or connect a node")) }
    let p = ui.painter();
    let key = id.with("place");
    if q.drag_started() { ui.data_mut(|d| d.insert_temp(key, range.place(*v))); }
    let before = *v;
    if q.dragged() {
        let fine = if ui.input(|i| i.modifiers.shift) { 0.12 } else { 1.0 };
        let at = (ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(range.place(*v)) + q.drag_delta().x / (170.0 * z.max(0.6)) * fine).clamp(-0.05, 1.05);
        ui.data_mut(|d| d.insert_temp(key, at));
        *v = range.value(at);
    }
    flat(p, r, 4.0 * z, if q.hovered() { lift(t.well, 10) } else { t.well });
    let place = range.place(*v);
    let zero = if range.low < 0.0 { range.place(0.0) } else { 0.0 };
    let bar = Rect::from_min_max(pos2(r.left() + r.width() * place.min(zero), r.top()), pos2(r.left() + r.width() * place.max(zero), r.bottom()));
    if bar.width() > 1.0 { flat(p, bar, 4.0 * z, mix(color, t.well, 0.72)) }
    if z >= 0.42 { label(p, (range.write)(*v), r.right_center() - vec2(6.0 * z, 0.0), Align2::RIGHT_CENTER, 10.5 * z, false, t.text, r.width() - 8.0); }
    let moved = *v != before;
    (q, moved)
}
type Id_ = eframe::egui::Id;

#[expect(clippy::too_many_arguments)]
fn setting(app: &mut App, ui: &mut Ui, r: Rect, id: Id_, b: &Node, set: &Setting, z: f32, s: &Shown, owner_: Id) {
    let t = th();
    let p = ui.painter().clone();
    let w = label(&p, set.title, r.left_center() + vec2(2.0 * z, 0.0), Align2::LEFT_CENTER, 11.0 * z, false, t.dim, r.width() * 0.6).width();
    let v = Rect::from_min_max(pos2(r.left() + (w + 9.0 * z).max(57.0 * z), r.top()), r.max);
    let put = |app: &mut App, gesture: bool, to: Value| { let (n, f) = (b.name.clone(), set.field); let g = format!("{n} {f}"); change(app, s, owner_, &format!("Change {n}"), gesture.then_some(g.as_str()), |x| x.set(&n, f, &to)); };
    let plain = |text: &str, hover: bool| { plate(&p, v, 4.0 * z, lift(t.raised, if hover { 22 } else { 12 }), lift(t.raised, 5), Some(lift(t.line, -4))); label(&p, text, v.center(), Align2::CENTER_CENTER, 10.5 * z, false, t.text, v.width() - 8.0 * z); };
    match &set.what {
        What::Choice(all, now) => {
            let q = ui.interact(v, id, Sense::click());
            plain(now, q.hovered());
            Popup::menu(&q).width(110.0).show(|ui| for x in all { if ui.selectable_label(*x == now, *x).clicked() { put(app, false, json!(x)); ui.close() } });
        }
        What::Set(now) => {
            let q = ui.interact(v, id, Sense::click());
            plain(now, q.hovered());
            Popup::menu(&q).width(170.0).show(|ui| ScrollArea::vertical().max_height(320.0).show(ui, |ui| for x in kanade_engine::packs::all() {
                let title = kanade_engine::packs::about(&x).map_or_else(|| x.clone(), |a| a.title.clone());
                if ui.selectable_label(x == *now, title).clicked() { put(app, false, json!(x)); ui.close() }
            }));
        }
        What::Number(x, range) => {
            let mut x = *x;
            let (q, moved) = value(ui, v, id, &mut x, range, b.color, z, None);
            if q.double_clicked() { put(app, false, json!(range.start)) } else if moved { put(app, true, json!(x.max(0.0))) }
        }
        What::Whole(x, low, high) => {
            let mut y = *x as f32;
            let (_, moved) = value(ui, v, id, &mut y, &Range::new(*low as f32, *high as f32, *x as f32, |v| format!("{:.0}", v.round())), b.color, z, None);
            if moved && y.round() as u8 != *x { put(app, true, json!(y.round() as u8)) }
        }
        What::Switch(on) => {
            let q = ui.interact(v, id, Sense::click());
            plain(if *on { "yes" } else { "no" }, q.hovered());
            if q.clicked() { put(app, false, json!(!on)) }
        }
        What::File(f) => {
            let q = ui.interact(v, id, Sense::click());
            let name = f.as_ref().filter(|f| !f.as_os_str().is_empty()).map(|f| f.file_stem().unwrap_or_default().to_string_lossy().into_owned());
            plain(name.as_deref().unwrap_or("choose..."), q.hovered());
            let q = q.on_hover_text("Click to choose a file, or drag one from the browser onto this node");
            if q.clicked() {
                let (n, song) = (b.name.clone(), s.id);
                app.work("Choosing", || FileDialog::new().add_filter("Sound", &kanade_studio::mapping::ENDINGS).pick_file().ok_or(kanade_core::Error(String::new())), move |app, f| {
                    if let Some(s) = app.shown_with(Some(owner_)).filter(|s| s.id == song) { change(app, &s, owner_, "Choose a recording", None, |x| x.set(&n, "file", &json!(f))); }
                });
            }
        }
    }
}

/// Adds a node where it was asked for, connected if a wire led there.
#[expect(clippy::too_many_arguments)]
fn add(app: &mut App, s: &Shown, owner_: Id, x: &Patch, effect: bool, kind: &str, at: Pos2, from: Option<String>, file: Option<Value>) {
    let places = nodes(x, effect);
    let mut name = String::new();
    if change(app, s, owner_, &format!("Add {}", title(kind).to_lowercase()), None, |x| {
        name = x.add(kind, None)?;
        for b in places { x.places.entry(b.name).or_insert(b.rect.min.into()); }
        x.places.insert(name.clone(), [at.x.round(), at.y.round()]);
        if let Some(f) = &file { x.set(&name, "file", f)? }
        if effect && ["recording", "grains", "string", "metal"].contains(&kind) { x.set_formula(&name, if ["recording", "grains"].contains(&kind) { "speed" } else { "hz" }, Formula::Number(if ["recording", "grains"].contains(&kind) { 1.0 } else { 220.0 }))? }
        else if effect { for k in ["hz", "speed"] { if x.formula(&name, k).is_some_and(|f| f.names().contains(&"hz".to_owned())) { x.set_formula(&name, k, Formula::Number(220.0))? } } }
        if let Some(f) = &from && let Some(k) = x.parts.last().and_then(|p| p.kind.sockets().first().map(|k| k.name.to_string())) { x.connect(f, &name, &k, Join::Instead)? }
        Ok(())
    }) { app.nodes.chosen = [name].into() }
}

fn adding(app: &mut App, ui: &mut Ui, canvas: Rect, s: &Shown, owner_: Id, x: &Patch, effect: bool) {
    let Some((at, from, mut find, fresh)) = app.nodes.adding.clone() else { return };
    let t = th();
    let mut pick = None;
    let mut open = true;
    let place = pos2(at.x.min(canvas.right() - 236.0).max(canvas.left() + 4.0), at.y.min(canvas.bottom() - 330.0).max(canvas.top() + 4.0));
    let r = Area::new(ui.scope_id().with("adding")).order(Order::Foreground).fixed_pos(place).show(ui.ctx(), |ui| Frame::popup(ui.style()).show(ui, |ui| {
        ui.set_width(220.0);
        let f = ui.add(TextEdit::singleline(&mut find).hint_text("Search nodes").desired_width(f32::INFINITY));
        if fresh { f.request_focus() }
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        if ui.input(|i| i.key_pressed(Key::Escape)) { open = false }
        let words = find.to_lowercase();
        let fits = |a: &str, b: &str, c: &str| words.split_whitespace().all(|w| a.to_lowercase().contains(w) || b.to_lowercase().contains(w) || c.to_lowercase().contains(w));
        ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let mut group = "";
            let mut line = |ui: &mut Ui, g: &'static str, key: &str, name: &str, about: &str| {
                if g != group { group = g; ui.add_space(5.0); ui.label(RichText::new(g.to_uppercase()).size(9.5).family(bold()).color(t.faint)); }
                let r = ui.add_sized([ui.available_width(), 23.0], Button::selectable(false, "").frame_when_inactive(false)).on_hover_text(about);
                flat(ui.painter(), Rect::from_center_size(r.rect.left_center() + vec2(12.0, 0.0), Vec2::splat(8.0)), 2.5, group_color(key));
                label(ui.painter(), name, r.rect.left_center() + vec2(24.0, 0.0), Align2::LEFT_CENTER, 12.5, false, t.text, r.rect.width() - 28.0);
                if r.clicked() || enter && pick.is_none() { pick = Some(key.to_owned()) }
            };
            for k in SORTS.iter().filter(|k| k.key != "extension" && !(effect && k.key == "envelope") && !(from.is_some() && ["knob", "noise", "envelope"].contains(&k.key)) && fits(k.title, k.about, k.key)) { line(ui, k.group, k.key, k.title, k.about) }
            for e in extension::all().iter().filter(|e| e.about.sound && fits(&e.about.name, &e.about.about, "extension")) { line(ui, "Extensions", &e.about.name, &e.about.name, &e.about.about) }
            if from.is_none() {
                ui.add_space(4.0);
                if ui.button("Install an extension...").on_hover_text("A WebAssembly file with sound maths of its own. It can reach nothing but the sound").clicked() { open = false; crate::browser::ask_extension(app) }
            }
        });
    }));
    app.nodes.adding = Some((at, from.clone(), find, false));
    if !fresh && ui.input(|i| i.pointer.any_pressed()) && !r.response.contains_pointer() { open = false }
    if let Some(k) = pick {
        let q = ((place - canvas.min) / app.nodes.zoom + app.nodes.corner).to_pos2();
        add(app, s, owner_, x, effect, &k, q, from, None);
        open = false;
    }
    if !open { app.nodes.adding = None }
}

fn asking(app: &mut App, ui: &mut Ui, s: &Shown, owner_: Id) {
    let Some((from, to, socket, at)) = app.nodes.asking.clone() else { return };
    let mut done = false;
    let r = Area::new(ui.scope_id().with("asking")).order(Order::Foreground).fixed_pos(at + vec2(8.0, -10.0)).show(ui.ctx(), |ui| Frame::popup(ui.style()).show(ui, |ui| {
        ui.set_width(230.0);
        ui.label(RichText::new("Something is connected here already").size(11.5).color(th().dim));
        for (text, about, how) in [("Mix both", "Both are heard: they are added", Join::Add), ("Let it control the other", "They are multiplied, for example a tone with its envelope", Join::Multiply), ("Take its place", "What was there is no longer connected", Join::Instead)] {
            if ui.add_sized([ui.available_width(), 25.0], Button::new(text)).on_hover_text(about).clicked() { change(app, s, owner_, "Connect nodes", None, |x| x.connect(&from, &to, &socket, how)); done = true }
        }
    }));
    if done || ui.input(|i| i.key_pressed(Key::Escape) || i.pointer.any_pressed()) && !r.response.contains_pointer() { app.nodes.asking = None }
}

fn typing(app: &mut App, ui: &mut Ui, canvas: Rect, s: &Shown, owner_: Id, x: &Patch, effect: bool) {
    let Some((name, socket, mut text, fresh)) = app.nodes.typing.clone() else { return };
    let t = th();
    let Some(b) = nodes(x, effect).into_iter().find(|b| b.name == name) else { app.nodes.typing = None; return };
    let at = match &socket { Some(k) => socket_at(&b, k).unwrap_or(b.rect.min), None => b.rect.min + vec2(0.0, 8.0) };
    let at = canvas.min + (at.to_vec2() - app.nodes.corner) * app.nodes.zoom;
    let (mut done, mut keep) = (false, false);
    let r = Area::new(ui.scope_id().with("typing")).order(Order::Foreground).fixed_pos(pos2(at.x.clamp(canvas.left() + 4.0, (canvas.right() - 330.0).max(canvas.left() + 4.0)), (at.y - 14.0).clamp(canvas.top() + 4.0, (canvas.bottom() - 90.0).max(canvas.top() + 4.0)))).show(ui.ctx(), |ui| Frame::popup(ui.style()).show(ui, |ui| {
        ui.set_width(if socket.is_some() { 310.0 } else { 180.0 });
        let f = ui.add(TextEdit::singleline(&mut text).desired_width(f32::INFINITY));
        if fresh { f.request_focus() }
        if socket.is_some() {
            let names: Vec<&str> = Patch::known(effect).iter().copied().chain(x.nodes()).collect();
            ui.add(Label::new(RichText::new(format!("A number, or a calculation with {}\nFunctions: sin cos tanh abs sqrt floor fract db up note min max clamp mix", names.join(", "))).size(11.0).color(t.dim)).wrap());
        }
        if ui.input(|i| i.key_pressed(Key::Enter)) { (done, keep) = (true, true) }
        if ui.input(|i| i.key_pressed(Key::Escape)) { done = true }
    }));
    if !fresh && ui.input(|i| i.pointer.any_pressed()) && !r.response.contains_pointer() { (done, keep) = (true, true) }
    app.nodes.typing = Some((name.clone(), socket.clone(), text.clone(), false));
    if !done { return }
    app.nodes.typing = None;
    if !keep { return }
    match socket {
        Some(k) => { let f = Formula::read(&text); if x.formula(&name, &k).as_ref() != Some(&f) && !text.trim().is_empty() { change(app, s, owner_, &format!("Change {name}"), None, |x| x.set_formula(&name, &k, f)); } }
        None => { let n = text.trim().replace(' ', "_"); if n != name && !n.is_empty() && change(app, s, owner_, "Rename a node", None, |x| x.rename(&name, &n)) { app.nodes.chosen = [n].into() } }
    }
}

/// Where something is drawn: a node, what it gives (`None`), or one of its sockets.
#[cfg(test)]
pub fn spot(app: &App, s: &Shown, name: &str, socket: Option<&str>) -> Pos2 {
    let owner_ = app.nodes.owner.unwrap().1;
    let (x, effect) = patch_of(&s.p, owner_).unwrap();
    let b = nodes(&x, effect).into_iter().find(|b| b.name == owner(name)).unwrap();
    let at = match socket {
        Some("") => b.rect.min + vec2(40.0, HEAD * 0.5),
        Some(k) => socket_at(&b, k).unwrap(),
        None => pos2(b.rect.right(), b.rect.top() + b.outs.iter().find(|o| o.0 == name).unwrap().1),
    };
    app.places[&crate::app::Tab::Nodes].min + vec2(0.0, 40.0) + (at.to_vec2() - app.nodes.corner) * app.nodes.zoom
}
