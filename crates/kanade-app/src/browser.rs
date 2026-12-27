//! Plugins and sound folders to take things from.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::*;
use kanade_core::{EffectKind, Instrument, Synth};
use kanade_plugins::Found;
use kanade_studio::mapping;

use crate::files::FileDialog;
use crate::app::{App, Gift, Shown};
use crate::look::*;
use crate::{mixer, sound};

type Sounds = Arc<Vec<(i32, i32, String)>>;

#[derive(Default)]
pub struct Browser {
    search: String,
    open: HashSet<PathBuf>,
    lists: HashMap<PathBuf, Vec<PathBuf>>,
    /// Search results, for the words and folders they belong to.
    found: Option<(String, Vec<PathBuf>)>,
    fonts: HashMap<PathBuf, Option<Sounds>>,
    wanted: Vec<PathBuf>,
    library: Option<Arc<Vec<Found>>>,
    /// Open groups of plugins.
    groups: HashSet<String>,
    /// A sound that is about to be kept, with its name, what it is good for, and whether it is an effect.
    keeping: Option<(kanade_core::Patch, String, bool)>,
    /// Ready-made sounds whose recordings are not here, for one state of the instruments.
    lacking: (u64, HashSet<String>),
}

impl Browser {
    pub fn look_again(&mut self) {
        self.library = None;
    }
    pub fn keep_sound(&mut self, x: &kanade_core::Patch, effect: bool) {
        self.keeping = Some((x.clone(), x.tags.join(", "), effect));
    }
    pub fn open_groups(&mut self, names: &[&str]) {
        self.groups.extend(names.iter().map(|n| (*n).to_owned()));
    }
    pub fn show_recordings(&mut self, f: &Path) {
        self.lists.remove(f);
        self.open.insert(f.to_owned());
    }
    pub fn plugins(&self) -> Arc<Vec<Found>> {
        self.library.clone().unwrap_or_default()
    }
    pub fn font(&self, path: &Path) -> Option<Sounds> {
        self.fonts.get(path).cloned().flatten()
    }
    /// Reads the list of sounds in a SoundFont, unless that is done or under way.
    pub fn read_font(&mut self, path: &Path) {
        if !self.fonts.contains_key(path) {
            self.fonts.insert(path.to_owned(), None);
            self.wanted.push(path.to_owned());
        }
    }
    fn inside(&mut self, folder: &Path) -> Vec<PathBuf> {
        self.lists.entry(folder.to_owned()).or_insert_with(|| {
            let mut l: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir() || usable(p)).collect();
            l.sort_by_key(|p| (!p.is_dir(), p.file_name().unwrap_or_default().to_string_lossy().to_lowercase()));
            l
        }).clone()
    }
}

fn usable(p: &Path) -> bool {
    mapping::is_sound(p) || is_font(p)
}
fn is_font(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sf2"))
}

pub fn show(app: &mut App, ui: &mut Ui, r: Rect, s: Option<&Shown>) {
    let t = th();
    let p = ui.painter().clone();
    p.rect_filled(r, 0.0, t.panel);
    p.vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0, lift(t.bg, -8)));
    if app.browser.library.is_none() { app.browser.library = Some(Arc::new(if cfg!(test) { vec![] } else { app.studio.plugins() })) }
    for f in std::mem::take(&mut app.browser.wanted) {
        let g = f.clone();
        app.work("Reading sounds", move || mapping::font_sounds(std::fs::File::open(&g)?), move |app, list| { app.browser.fonts.insert(f, Some(Arc::new(list))); });
    }
    let field = Rect::from_min_size(r.min + vec2(12.0, 12.0), vec2(r.width() - 25.0, 30.0));
    plate(&p, field, 8.0, t.well, t.well, Some(lift(t.line, -8)));
    p.circle_stroke(field.left_center() + vec2(14.0, -1.0), 4.4, Stroke::new(1.5, t.dim));
    p.line_segment([field.left_center() + vec2(17.2, 2.4), field.left_center() + vec2(20.5, 5.7)], Stroke::new(1.5, t.dim));
    let mut search = app.browser.search.clone();
    ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_max(field.min + vec2(26.0, 3.0), field.max - vec2(4.0, 3.0))), |ui| {
        ui.add(TextEdit::singleline(&mut search).frame(Frame::NONE).hint_text("Search").desired_width(f32::INFINITY).margin(vec2(2.0, 4.0)));
    });
    if search != app.browser.search {
        app.browser.search = search.clone();
        app.browser.found = None;
    }
    let words: Vec<String> = search.to_lowercase().split_whitespace().map(str::to_owned).collect();
    if words.iter().any(|w| w.len() > 1) && app.browser.found.is_none() {
        app.browser.found = Some((search.clone(), vec![]));
        let (folders, text) = (app.studio.sound_folders(), search.clone());
        app.work("Searching", move || Ok(folders.iter().filter_map(|f| mapping::find(f, &text, 300).ok()).flatten().take(300).collect::<Vec<_>>()), move |app, list| {
            // Only the newest search counts.
            if app.browser.search == search { app.browser.found = Some((search, list)) }
        });
    }
    let body = Rect::from_min_max(pos2(r.left(), field.bottom() + 8.0), r.max);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(body).id_salt("tree"));
    ui.set_clip_rect(body);
    let Some(s) = s else { return };
    ScrollArea::vertical().auto_shrink(false).show(&mut ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let hit = |n: &str| words.iter().all(|w| n.to_lowercase().contains(w));
        let all = app.browser.plugins();
        let searching = !words.is_empty();
        head(ui, "INSTRUMENTS");
        if hit("Kanade synth") {
            let gift = Gift::New("Synth".into(), Instrument::Synth(Synth::default()));
            offer(app, ui, 0, "Kanade synth", t.accent, gift, s);
        }
        if hit("New sound nodes editor") && line(ui, 0, "New sound from nodes...", Some(t.accent), None, false).on_hover_text("Opens the sound editor with a small sound to begin with, on a track of its own").clicked() {
            sound::add(app, s, "New sound", crate::nodes::new_sound());
            app.view(s).tab = Some(crate::app::Tab::Nodes);
        }
        if words.is_empty() && !app.studio.is_fetching() && kanade_studio::sources::all().first().is_some_and(|s| !app.browser.lacking.1.is_empty() && s.here() == 0)
            && line(ui, 0, "Get real instruments...", Some(WARM), None, false).on_hover_text("Violins, flutes, horns, harp, piano and more, recorded note by note. They are free").clicked() { app.dialogs.offer = Some((kanade_studio::sources::all()[0].name.clone(), String::new())) }
        library(app, ui, false, &words, s);
        plugins(app, ui, &all, |x| x.instrument == Some(true), &hit, searching, s);
        ui.add_space(12.0);
        head(ui, "EFFECTS");
        if group(app, ui, "Kanade effects", mixer::BUILT_IN.len(), searching) {
            for (kind, name) in mixer::BUILT_IN {
                if let (true, Some(k)) = (hit(name), EffectKind::preset(kind)) { offer(app, ui, 1, name, t.accent, Gift::Effect(name.into(), k), s) }
            }
        }
        library(app, ui, true, &words, s);
        plugins(app, ui, &all, |x| x.instrument != Some(true), &hit, searching, s);
        let more = line(ui, 0, "+ Add plugins...", None, None, false);
        Popup::menu(&more).width(300.0).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
            ui.label("Install a plugin with its own installer, then press \"Look again\". Kanade finds it by itself.");
            ui.label("VST3 and 64-bit VST2 plugins (.dll) work here. A .dll may lie in a folder of its own: choose that below.");
            if ui.button("Look again").clicked() {
                app.browser.library = None;
                app.toast("Looked for plugins", false);
                ui.close();
            }
            if ui.button("Look in another folder too...").clicked() {
                app.work("Choosing", || FileDialog::new().pick_folder().ok_or(kanade_core::Error(String::new())), |app, f| {
                    if !app.settings.plugin_folders.contains(&f) { app.settings.plugin_folders.push(f) }
                    app.browser.library = None;
                    app.save_settings();
                });
                ui.close();
            }
        }));
        ui.add_space(12.0);
        head(ui, "YOUR SOUNDS");
        if let (false, Some((_, list))) = (words.is_empty(), app.browser.found.clone()) {
            for f in list { file(app, ui, &f, 0, s) }
        } else {
            let kept = app.studio.recordings.clone();
            if kept.is_dir() { folder(app, ui, &kept, 0, s, false) }
            for f in app.studio.sound_folders() { folder(app, ui, &f, 0, s, true) }
        }
        ui.add_space(6.0);
        if line(ui, 0, if s.status.recording.is_some() { "Stop recording" } else { "Record a sound" }, Some(BAD), None, false).on_hover_text("Records from the microphone, without the song. The sound can then become an instrument").clicked() { app.record(s, None) }
        if line(ui, 0, "+ Add a folder...", None, None, false).clicked() {
            app.work("Choosing", || FileDialog::new().pick_folder().ok_or(kanade_core::Error(String::new())), |app, f| {
                if !app.settings.folders.contains(&f) { app.settings.folders.push(f.clone()) }
                app.browser.open.insert(f);
                app.save_settings();
            });
        }
        ui.add_space(20.0);
    });
}

/// The sounds that are ready to use, in their groups.
fn library(app: &mut App, ui: &mut Ui, effect: bool, words: &[String], s: &Shown) {
    let t = th();
    let all = app.studio.ready();
    // Looking for files takes a moment, so it is done when instruments come or go.
    let state = kanade_engine::packs::changes();
    if app.browser.lacking.0 != state { app.browser.lacking = (state, all.iter().filter(|r| !kanade_studio::sources::missing(&r.patch).is_empty()).map(|r| r.patch.name.clone()).collect()) }
    let mut groups: Vec<&str> = all.iter().filter(|r| r.effect == effect).map(|r| r.group.as_str()).collect();
    groups.dedup();
    for g in groups {
        let inside: Vec<&kanade_studio::ready::Ready> = all.iter().filter(|r| r.effect == effect && r.group == g && r.fits(words)).collect();
        // Both lists may have such a group.
        let title = if g == kanade_studio::ready::OWN { if effect { "Effects you kept" } else { "Sounds you kept" } } else { g };
        if inside.is_empty() || !group(app, ui, title, inside.len(), !words.is_empty()) { continue }
        let (mut family, mut shown) = ("", true);
        for r in inside {
            // Collections are large, so each family of theirs is a folder. They follow each other.
            if words.is_empty() && r.family != family {
                family = &r.family;
                shown = fold(app, ui, 1, family, &Path::new("collection").join(g).join(family));
            }
            if !shown { continue }
            let depth = if family.is_empty() { 1 } else { 2 };
            let gift = match (r.instrument(), r.kind()) { (Some(i), _) => Gift::New(r.patch.name.clone(), i), (_, Some(k)) => Gift::Effect(r.patch.name.clone(), k), _ => continue };
            let playing = app.preview.as_ref().is_some_and(|v| v.path == crate::app::taste_of(r) && v.live.status().playing);
            let lacks = app.browser.lacking.1.contains(&r.patch.name);
            let about = [r.patch.about.as_str(), &r.patch.tags.join(", "), if lacks { "Its recordings are not on this computer yet. Click to get them, for free" } else { "Click to hear it" }].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n");
            if offer_with(app, ui, depth, &r.patch.name, if lacks { t.faint } else { t.accent }, gift, s, &about, r.own.is_some(), playing) { app.taste(r) }
        }
    }
}

/// Asks for a name before a sound is kept.
pub fn keeping(app: &mut App, ctx: &Context) {
    let Some((mut x, mut tags, effect)) = app.browser.keeping.take() else { return };
    let (mut open, mut done, mut yes) = (true, false, false);
    Window::new("Keep this sound").open(&mut open).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, Vec2::ZERO).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.label(RichText::new("It is then in the browser for all your songs, and assistants find it too.").color(th().dim));
        Grid::new("keep").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
            for (name, text, hint) in [("Name", &mut x.name, "Morning bell"), ("What it is", &mut x.about, "A soft bell with a long echo"), ("Good for", &mut tags, "calm, melody")] {
                ui.label(name);
                ui.add(TextEdit::singleline(text).hint_text(hint).desired_width(240.0));
                ui.end_row();
            }
        });
        ui.horizontal(|ui| {
            yes = ui.add_enabled(!x.name.trim().is_empty(), Button::new("Keep it")).clicked();
            done = ui.button("Cancel").clicked();
        });
    });
    if yes {
        x.tags = tags.split(',').map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty()).collect();
        match app.studio.keep_ready(&x, effect) { Ok(_) => app.toast(format!("{} is now in the browser", x.name), false), Err(e) => app.toast(e.0, true) }
    } else if open && !done { app.browser.keeping = Some((x, tags, effect)) }
}

/// Lets the user choose a WebAssembly file to install.
pub fn ask_extension(app: &mut App) {
    let studio = app.studio.clone();
    app.work("Installing an extension", move || {
        let f = FileDialog::new().add_filter("Extension", &["wasm", "wat"]).pick_file().ok_or(kanade_core::Error(String::new()))?;
        studio.install(&std::fs::read(f)?)
    }, |app, e| {
        crate::panels::forget(app, &e.about.name);
        // The first thing to see is its panel, which asks what it may do.
        if e.about.panel { crate::panels::open(app, &e.about.name) }
        app.toast(format!("Installed {}: {}", e.about.title(), e.about.about), false)
    });
}

fn head(ui: &mut Ui, text: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    label(ui.painter(), text, r.left_center() + vec2(16.0, 0.0), Align2::LEFT_CENTER, 10.0, true, th().faint, r.width() - 40.0);
}

/// The line of a group. Says whether what is inside should be shown.
fn group(app: &mut App, ui: &mut Ui, name: &str, count: usize, searching: bool) -> bool {
    if searching { return true }
    let open = app.browser.groups.contains(name);
    let x = line_beside(ui, 0, name, None, Some(open), false, 34.0).on_hover_text(name);
    label(ui.painter(), count.to_string(), x.rect.right_center() - vec2(18.0, 0.0), Align2::RIGHT_CENTER, 11.0, false, th().faint, 30.0);
    if x.clicked() && !app.browser.groups.remove(name) { app.browser.groups.insert(name.to_owned()); }
    open
}

fn plugins(app: &mut App, ui: &mut Ui, all: &[Found], want: impl Fn(&Found) -> bool, hit: &impl Fn(&str) -> bool, searching: bool, s: &Shown) {
    let mut names: Vec<&'static str> = all.iter().filter(|x| want(x)).map(|x| x.group).collect();
    // The groups without a clear purpose come last.
    names.sort_by_key(|g| (g.starts_with("Other") || g.starts_with("Not"), *g));
    names.dedup();
    for g in names {
        let inside: Vec<&Found> = all.iter().filter(|x| x.group == g && want(x)).collect();
        if !group(app, ui, g, inside.len(), searching) { continue; }
        // Searching for "reverb" also finds those that only their group calls one.
        for x in inside.into_iter().filter(|x| hit(&format!("{} {g}", x.name))) {
            if !x.sounds.is_empty() && !searching { sounds(app, ui, x, s); continue }
            let gift = if x.instrument == Some(false) { Gift::Effect(x.name.clone(), EffectKind::Plugin(x.plugin())) } else { Gift::New(x.name.clone(), Instrument::Plugin(x.plugin())) };
            offer(app, ui, if searching { 0 } else { 1 }, &x.name, PLUGIN, gift, s);
        }
        if !searching { continue }
        // Ready-made sounds, as many as one would look through.
        let found = all.iter().filter(|x| x.group == g && want(x)).flat_map(|x| x.sounds.iter().map(move |n| (x, n))).filter(|(x, n)| hit(&format!("{} {}", x.name, n.0)));
        for (x, n) in found.take(100) { ready(app, ui, 1, x, n, &format!("{}: {}", x.name, n.0), s) }
    }
}

const PLUGIN: Color32 = Color32::from_rgb(104, 168, 232);

/// An instrument with its ready-made sounds, in their folders.
fn sounds(app: &mut App, ui: &mut Ui, x: &Found, s: &Shown) {
    let place = Path::new("ready-made").join(&x.name);
    if !fold(app, ui, 1, &x.name, &place) { return }
    offer(app, ui, 2, "As it comes", PLUGIN, Gift::New(x.name.clone(), Instrument::Plugin(x.plugin())), s);
    let mut last = "";
    for n in x.sounds.iter() {
        let Some((f, own)) = n.0.split_once('/') else { ready(app, ui, 2, x, n, &n.0, s); continue };
        let inside = place.join(f);
        // They are sorted, so those of a folder follow each other.
        if f != last { fold(app, ui, 2, f, &inside); last = f; }
        if app.browser.open.contains(&inside) { ready(app, ui, 3, x, n, own, s) }
    }
}
fn fold(app: &mut App, ui: &mut Ui, depth: usize, name: &str, place: &Path) -> bool {
    let open = app.browser.open.contains(place);
    if line(ui, depth, name, None, Some(open), false).clicked() && !app.browser.open.remove(place) { app.browser.open.insert(place.to_owned()); }
    open
}
/// One ready-made sound. Its file is read only when it is wanted.
fn ready(app: &mut App, ui: &mut Ui, depth: usize, x: &Found, n: &(String, PathBuf), text: &str, s: &Shown) {
    let r = line(ui, depth, text, Some(PLUGIN), None, false).on_hover_text(format!("A sound of {}, which FL Studio plays unseen. Double-click to add a track with it. Dropped on a track, it takes the place of that track's sound", x.name));
    let twice = r.double_clicked();
    if !twice && !r.drag_started() { return }
    let name = n.0.rsplit('/').next().unwrap_or_default().to_owned();
    match x.with(n) {
        Ok(p) if twice => sound::add(app, s, &name, Instrument::Plugin(p)),
        Ok(p) => r.dnd_set_drag_payload(Gift::New(name, Instrument::Plugin(p))),
        Err(e) => app.toast(e.0, true),
    }
}

/// A line that can be dragged into the song, or double-clicked.
fn offer(app: &mut App, ui: &mut Ui, depth: usize, name: &str, mark: Color32, gift: Gift, s: &Shown) {
    offer_with(app, ui, depth, name, mark, gift, s, "", false, false);
}
/// The same with more to say. Tells whether it was clicked, to be heard.
#[expect(clippy::too_many_arguments)]
fn offer_with(app: &mut App, ui: &mut Ui, depth: usize, name: &str, mark: Color32, gift: Gift, s: &Shown, about: &str, own: bool, on_air: bool) -> bool {
    let strip = app.view(s).track;
    let there = app.on(s, strip);
    let on = there.p.track(strip).map_or("Master", |m| m.name.as_str());
    let x = line(ui, depth, name, Some(mark), None, on_air);
    let x = if about.is_empty() { x } else { x.on_hover_text(about) };
    let x = x.on_hover_text(match &gift {
        Gift::Effect(..) => format!("Changes a sound. Drag it onto a track or onto one recording, or double-click to put it on {on}"),
        _ => "Plays notes. Double-click to add a track with it. Dropped on a track, it takes the place of that track's sound".into(),
    });
    x.dnd_set_drag_payload(gift.clone());
    let mut add = x.double_clicked();
    let heard = x.clicked() && !add;
    let mut open = false;
    let mut other = None;
    x.context_menu(|ui| {
        let (yes, no) = match &gift { Gift::Effect(..) => (format!("Put it on {on}"), "Use it as an instrument"), _ => ("Add a track with it".into(), "Use it as an effect") };
        if ui.button(yes).clicked() { add = true; ui.close(); }
        if matches!(&gift, Gift::New(_, Instrument::Patch(_)) | Gift::Effect(_, EffectKind::Patch(_))) && ui.button("Change a copy of it...").on_hover_text("Adds it to the song and opens it in the sound editor. The one here stays as it is").clicked() { (add, open) = (true, true); ui.close(); }
        if own && ui.button("Take it out of your sounds").on_hover_text("Songs that use it keep it").clicked() {
            if let Err(e) = app.studio.drop_sound(name) { app.toast(e.0, true) }
            ui.close();
        }
        // In case it was sorted wrongly.
        if let Gift::Effect(n, EffectKind::Plugin(r)) | Gift::New(n, Instrument::Plugin(r)) = &gift
            && ui.button(no).clicked() {
                other = Some(if matches!(gift, Gift::Effect(..)) { Gift::New(n.clone(), Instrument::Plugin(r.clone())) } else { Gift::Effect(n.clone(), EffectKind::Plugin(r.clone())) });
                ui.close();
            }
    });
    match if add { Some(gift) } else { other } {
        Some(Gift::Effect(n, k)) => mixer::add_effect(app, &there, strip, &n, k),
        Some(Gift::New(n, i)) => sound::add(app, s, &n, i),
        _ => {}
    }
    if open {
        let v = app.view(s);
        v.tab = Some(crate::app::Tab::Nodes);
        app.nodes.effect = v.effect;
    }
    heard
}

fn arrow(p: &Painter, c: Pos2, open: bool, color: Color32) {
    triangle(p, if open { [c + vec2(-4.0, -2.0), c + vec2(4.0, -2.0), c + vec2(0.0, 3.0)] } else { [c + vec2(-2.0, -4.0), c + vec2(3.0, 0.0), c + vec2(-2.0, 4.0)] }, color);
}

pub fn line(ui: &mut Ui, depth: usize, text: &str, mark: Option<Color32>, open: Option<bool>, on: bool) -> Response {
    line_beside(ui, depth, text, mark, open, on, 0.0)
}

/// The same, with some room at its right end for something else.
fn line_beside(ui: &mut Ui, depth: usize, text: &str, mark: Option<Color32>, open: Option<bool>, on: bool, room: f32) -> Response {
    let (r, x) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::click_and_drag());
    if !ui.is_rect_visible(r) { return x }
    let t = th();
    let p = ui.painter();
    let q = r.shrink2(vec2(8.0, 0.5));
    if on { plate(p, q, 6.0, mix(t.accent, t.bg, 0.74), mix(t.accent, t.bg, 0.78), Some(mix(t.accent, t.bg, 0.5))) } else if x.hovered() { flat(p, q, 6.0, lift(t.panel, 12)) }
    let mut left = q.left() + 10.0 + depth as f32 * 12.0;
    if let Some(o) = open { arrow(p, pos2(left + 3.0, r.center().y), o, t.dim); left += 14.0; }
    if let Some(c) = mark { flat(p, Rect::from_center_size(pos2(left + 3.5, r.center().y), Vec2::splat(7.0)), 2.0, c); left += 16.0; }
    label(p, text, pos2(left, r.center().y), Align2::LEFT_CENTER, 12.5, false, if on || x.hovered() { t.text } else { mix(t.text, t.dim, 0.45) }, q.right() - left - 6.0 - room);
    x
}

fn folder(app: &mut App, ui: &mut Ui, f: &Path, depth: usize, s: &Shown, root: bool) {
    let open = app.browser.open.contains(f);
    let fl = root && app.studio.fl_recordings() == Some(f);
    let x = line(ui, depth, &if fl { "FL Studio".into() } else { f.file_name().unwrap_or_default().to_string_lossy() }, None, Some(open), false);
    let x = if fl { x.on_hover_text("The recordings that come with your FL Studio. They stay where they are. Image-Line's terms apply to them") } else { x };
    if x.clicked() && !app.browser.open.remove(f) { app.browser.open.insert(f.to_owned()); }
    x.dnd_set_drag_payload(Gift::Folder(f.to_owned()));
    x.context_menu(|ui| {
        if ui.button("Make an instrument of these recordings").on_hover_text("Reads the notes from the file names").clicked() { sound::add_folder(app, s, f.to_owned()); ui.close(); }
        if ui.button("Read again").clicked() { app.browser.lists.retain(|k, _| !k.starts_with(f)); ui.close(); }
        if root && ui.button("Take out of the list").clicked() { app.settings.folders.retain(|x| x != f); app.settings.fl_samples &= !fl; app.save_settings(); ui.close(); }
    });
    if open {
        for e in app.browser.inside(f) {
            if e.is_dir() { folder(app, ui, &e, depth + 1, s, false) } else { file(app, ui, &e, depth + 1, s) }
        }
    }
}

fn file(app: &mut App, ui: &mut Ui, f: &Path, depth: usize, s: &Shown) {
    let font = is_font(f);
    let on = app.preview.as_ref().is_some_and(|v| v.path == f);
    let x = line(ui, depth, &f.file_stem().unwrap_or_default().to_string_lossy(), Some(if font { WARM } else { Color32::from_rgb(126, 196, 128) }), None, on);
    if font {
        x.dnd_set_drag_payload(Gift::New(f.file_stem().unwrap_or_default().to_string_lossy().into_owned(), Instrument::SoundFont { path: f.to_owned(), bank: 0, program: 0 }));
        if x.on_hover_text("Holds many instruments. Drag it into the song, or double-click to add a track with it").double_clicked() { sound::add_font(app, s, f.to_owned()) }
        return;
    }
    x.dnd_set_drag_payload(Gift::Sound(f.to_owned()));
    if x.clicked() { app.listen_to(f.to_owned()) }
    x.context_menu(|ui| {
        if ui.button("Place at the playhead").clicked() { crate::timeline::place_recording(app, s, f.to_owned(), s.status.beat, usize::MAX); ui.close(); }
        if ui.button("Play it on the keyboard").on_hover_text("Makes an instrument of this one sound. Kanade finds its note, and higher keys play it higher").clicked() { sound::add_sound(app, f.to_owned()); ui.close(); }
        if ui.button("Make a drum of it").clicked() {
            let name = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            sound::add(app, s, &name, Instrument::Sampler { zones: mapping::drums(&[f.to_owned()], 36), envelope: Default::default() });
            ui.close();
        }
    });
}
