//! A panel for songs that belong together: the songs of a folder, and what they share.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::*;
use kanade_core::theory::Key as Tone;
use kanade_core::{Author, Note, Recipe, Source};
use kanade_studio::collection::{self, Collection, Facts, Fit, KeptSound, Style, Theme};
use kanade_studio::text;

use crate::app::{App, Shown};
use crate::browser::line;
use crate::dialogs::{Rename, accent, modal, plain, row};
use crate::files::FileDialog;
use crate::look::*;

/// What the folder holds, as it was read last.
struct Known {
    c: Collection,
    songs: Vec<Facts>,
    themes: Vec<(Theme, Vec<Note>)>,
    sounds: Vec<KeptSound>,
    styles: Vec<Style>,
    recipes: Vec<Recipe>,
}

#[derive(Default)]
pub struct Shelf {
    known: Arc<Mutex<Option<Arc<Known>>>>,
    reading: Arc<AtomicBool>,
    asked: Option<(PathBuf, Instant)>,
    /// A style sheet being written, with its lists as text.
    style: Option<(Style, [String; 3])>,
    /// Ends the melody that is being heard.
    heard: Option<Arc<AtomicBool>>,
}

impl App {
    /// The collection to show: that of the song, or the one that was open last.
    fn shelf_folder(&self, s: &Shown) -> Option<PathBuf> {
        let path = s.song.lock().path.clone();
        path.as_deref().and_then(Collection::around).map(|c| c.folder).or_else(|| self.settings.collection.clone().filter(|f| f.join(collection::FILE).is_file()))
    }
    fn read_again(&mut self) {
        self.shelf.asked = None;
    }
    fn open_collection(&mut self, f: PathBuf) {
        self.settings.collection = Some(f);
        self.save_settings();
        self.read_again();
    }
}

/// Reads the folder again now and then, away from the window.
fn refresh(app: &mut App, folder: &Path) {
    let old = app.shelf.asked.as_ref().is_none_or(|(f, at)| f != folder || at.elapsed() > Duration::from_secs(3));
    if !old || app.shelf.reading.swap(true, Relaxed) { return }
    app.shelf.asked = Some((folder.to_owned(), Instant::now()));
    let (studio, known, reading, ctx, folder) = (app.studio.clone(), app.shelf.known.clone(), app.shelf.reading.clone(), app.ctx.clone(), folder.to_owned());
    std::thread::spawn(move || {
        let new = Collection::open(&folder).ok().map(|c| Arc::new(Known {
            songs: studio.facts(&c),
            themes: c.list::<Theme>().into_iter().map(|t| { let n = t.read_notes().unwrap_or_default(); (t, n) }).collect(),
            sounds: c.list(),
            styles: c.list(),
            recipes: c.list(),
            c,
        }));
        *known.lock().unwrap_or_else(|e| e.into_inner()) = new;
        reading.store(false, Relaxed);
        ctx.request_repaint();
    });
}

/// Plays a melody on a track without writing it anywhere.
fn hear(app: &mut App, s: &Shown, notes: &[Note], bpm: f64) {
    if let Some(x) = app.shelf.heard.take() { x.store(true, Relaxed) }
    let Some(track) = app.player(s) else { return app.toast("Choose a track with an instrument to hear it on", true) };
    let stop = Arc::new(AtomicBool::new(false));
    app.shelf.heard = Some(stop.clone());
    let live = s.live.clone();
    let beat = 60.0 / bpm.max(20.0);
    let mut list: Vec<(f64, u8, Option<f32>)> = notes.iter().flat_map(|n| [(n.start * beat, n.pitch, Some(n.velocity as f32 / 127.0)), ((n.start + n.length * 0.98) * beat, n.pitch, None)]).collect();
    list.sort_by(|a, b| a.0.total_cmp(&b.0));
    std::thread::spawn(move || {
        live.ready();
        let begin = Instant::now();
        let mut down = vec![];
        for (at, k, v) in list {
            while begin.elapsed().as_secs_f64() < at && !stop.load(Relaxed) { std::thread::sleep(Duration::from_millis(4)) }
            if stop.load(Relaxed) || at > 30.0 { break }
            live.key(track, k, v);
            if v.is_some() { down.push(k) } else { down.retain(|x| *x != k) }
        }
        down.into_iter().for_each(|k| live.key(track, k, None));
    });
}

fn head(ui: &mut Ui, text: &str) {
    ui.add_space(8.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    label(ui.painter(), text, r.left_center() + vec2(16.0, 0.0), Align2::LEFT_CENTER, 10.0, true, th().faint, r.width() - 24.0);
}

/// Grey words under a heading that has nothing yet.
fn hint(ui: &mut Ui, text: &str) {
    ui.horizontal_wrapped(|ui| { ui.add_space(16.0); ui.add(Label::new(RichText::new(text).size(11.5).color(th().dim)).wrap()); });
}

fn key_name(k: Option<Tone>) -> String {
    k.map_or("key unknown".into(), Tone::name)
}

pub fn show(app: &mut App, ui: &mut Ui, rect: Rect, s: &Shown) {
    ui.painter().rect_filled(rect, 0.0, th().panel);
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        let Some(folder) = app.shelf_folder(s) else { return nothing(app, ui, s) };
        refresh(app, &folder);
        let known = app.shelf.known.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match known.filter(|k| k.c.folder == folder) { Some(k) => all(app, ui, &k, s), None => hint(ui, "Reading...") }
    });
    write_style(app, ui, s);
}

/// How to begin.
fn nothing(app: &mut App, ui: &mut Ui, s: &Shown) {
    head(ui, "COLLECTION");
    hint(ui, "A folder of songs that belong together: an album, a film, a game. Its songs can share melodies, sounds and a style.");
    ui.add_space(8.0);
    let own = s.song.lock().path.as_ref().and_then(|p| p.parent().map(Path::to_owned));
    if let Some(f) = own && line(ui, 0, "Use the folder of this song", Some(th().accent), None, false).on_hover_text(f.display().to_string()).clicked() { create(app, f) }
    others(app, ui);
}

fn create(app: &mut App, f: PathBuf) {
    if !f.join(collection::FILE).is_file() && let Err(e) = Collection::create(&f, "") { return app.toast(e.0, true) }
    app.open_collection(f);
}

fn others(app: &mut App, ui: &mut Ui) {
    if line(ui, 0, "Choose a folder...", None, None, false).on_hover_text("An empty one, one with songs, or a collection").clicked() {
        app.work("Choosing", || FileDialog::new().pick_folder().ok_or(kanade_core::Error(String::new())), create);
    }
}

fn all(app: &mut App, ui: &mut Ui, k: &Arc<Known>, s: &Shown) {
    let t = th();
    ui.add_space(8.0);
    let x = line(ui, 0, &k.c.head.name, None, Some(true), false).on_hover_text(format!("{}\nClick for more", k.c.folder.display()));
    Popup::menu(&x).show(|ui| {
        if ui.button("Rename...").clicked() { app.dialogs.rename = Some(Rename::Collection(k.c.clone(), k.c.head.name.clone())) }
        if ui.button("Choose another folder...").clicked() { app.work("Choosing", || FileDialog::new().pick_folder().ok_or(kanade_core::Error(String::new())), create) }
    });
    let path = s.song.lock().path.clone();
    let inside = path.as_ref().is_some_and(|p| p.starts_with(&k.c.folder));
    if !inside { hint(ui, "The song on screen is not in here. Save it into this folder to add it.") }

    head(ui, "SONGS");
    let me = k.songs.iter().find(|f| Some(&f.path) == path.as_ref());
    let after: Vec<(&Facts, String)> = me.map(|m| collection::next(&k.songs, m)).unwrap_or_default();
    for f in &k.songs {
        let on = Some(&f.path) == path.as_ref();
        let near = after.iter().take(2).any(|x| x.0.path == f.path);
        let x = line(ui, 0, &format!("{}   {} {}", f.name, key_name(f.key), text::num(f.bpm)), Some(if on { t.accent } else if near { GOOD } else { t.faint }), None, on);
        let x = x.on_hover_ui(|ui| {
            ui.label(format!("{}, {} bpm, {}:{:02}", key_name(f.key), text::num(f.bpm), f.seconds as u64 / 60, f.seconds as u64 % 60));
            if let Some(n) = &f.style { ui.label(format!("Style: {n}")); }
            if !f.themes.is_empty() { ui.label(format!("Themes: {}", f.themes.join(", "))); }
            if let Some((_, why)) = after.iter().find(|x| x.0.path == f.path) { ui.label(RichText::new(format!("After {}: {why}", s.p.name)).color(if near { GOOD } else { t.dim })); }
        });
        if x.clicked() && !on { app.open(f.path.clone()) }
    }

    head(ui, "THEMES");
    if k.themes.is_empty() { hint(ui, "Melodies to use in several songs. A theme turns to the key and pace of the song it is placed in.") }
    let track = app.player(s);
    let on = track.and_then(|i| s.p.track(i).ok()).map(|t| t.name.clone());
    for (x, notes) in &k.themes {
        let r = theme(ui, x, notes);
        Popup::menu(&r).show(|ui| {
            if ui.button("Hear it").on_hover_text("On the chosen track").clicked() { hear(app, s, &x.fitted(s.p.key, false, 0).unwrap_or_default(), x.bpm) }
            if let (Some(i), Some(n)) = (track, &on) {
                let mut put = |fit: Fit| match app.studio.place_theme(&Author::User, &k.c, s.id, &x.name, i, s.status.beat.max(0.0), &fit) {
                    Ok((q, clip)) => { let v = app.view(s); v.pattern = Some(q); v.clips = [clip].into(); app.read_again() }
                    Err(e) => app.toast(e.0, true),
                };
                if ui.button(format!("Place it on {n}")).on_hover_text("Where the play line is, in the key of the song").clicked() { put(Fit::default()) }
                if ui.button(format!("Place it on {n} as it was written")).on_hover_text("With its own notes and lengths").clicked() { put(Fit { key: x.key.as_deref().and_then(|k| Tone::parse(k).ok()), stretch: Some(1.0), octaves: Some(0), ..Default::default() }) }
            }
            ui.separator();
            if ui.button("Remove from the collection").clicked() { gone::<Theme>(app, k, &x.name) }
        });
    }
    if let Some(q) = app.view(s).pattern.and_then(|q| s.p.pattern(q).ok()).filter(|q| !q.notes.is_empty()) && line(ui, 0, &format!("+ Keep \"{}\" as a theme", q.name), None, None, false).clicked() {
        app.dialogs.rename = Some(Rename::Theme(k.c.clone(), q.id, q.name.clone()));
    }

    head(ui, "SOUNDS");
    if k.sounds.is_empty() { hint(ui, "Instruments with their effects, to use in every song.") }
    for x in &k.sounds {
        let c = if let Source::Bus = x.track.source { t.faint } else { col(x.track.color) };
        let r = line(ui, 0, &x.name, Some(c), None, false);
        Popup::menu(&r).show(|ui| {
            let mut put = |onto| if let Some(id) = app.edit(s, &format!("Use the sound {}", x.name), |p| x.put(&k.c, p, onto)) { app.choose(s, id) };
            if ui.button("Use it on a new track").clicked() { put(None) }
            if let (Some(i), Some(n), Source::Instrument(_)) = (track, &on, &x.track.source) && ui.button(format!("Give it to {n}")).on_hover_text("Replaces its instrument and effects. The notes stay").clicked() { put(Some(i)) }
            ui.separator();
            if ui.button("Remove from the collection").clicked() { gone::<KeptSound>(app, k, &x.name) }
        });
    }
    let chosen = app.view(s).track;
    if let Some(x) = s.p.track(chosen).ok().filter(|x| x.id != kanade_core::MASTER) && line(ui, 0, &format!("+ Keep the sound of {}", x.name), None, None, false).clicked() {
        app.dialogs.rename = Some(Rename::Sound(k.c.clone(), x.id, x.name.clone()));
    }

    head(ui, "STYLE SHEETS");
    if k.styles.is_empty() { hint(ui, "Tempo, scales, instruments and tone that songs keep to. \"Check the song\" compares with it.") }
    for x in &k.styles {
        let on = s.p.style.as_ref().is_some_and(|n| n.eq_ignore_ascii_case(&x.name));
        let r = line(ui, 0, &x.name, Some(if on { t.accent } else { t.faint }), None, on);
        Popup::menu(&r).show(|ui| {
            if ui.button(if on { "This song no longer follows it" } else { "This song follows it" }).clicked() { app.edit(s, "Choose a style sheet", |p| { p.style = (!on).then(|| x.name.clone()); Ok(()) }); }
            if ui.button("Change...").clicked() { begin_style(app, x.clone()) }
            ui.separator();
            if ui.button("Remove from the collection").clicked() { gone::<Style>(app, k, &x.name) }
        });
    }
    if line(ui, 0, "+ Describe the style of this song", None, None, false).on_hover_text("Measures it, and lets you change what other songs should keep to").clicked() {
        let (studio, id, name) = (app.studio.clone(), s.id, s.p.name.clone());
        app.work("Measuring the song", move || studio.style_like(id, &name), begin_style);
    }

    head(ui, "FILES");
    for x in &k.recipes {
        let r = line(ui, 0, &format!("Recipe: {}", x.name), Some(t.faint), None, false);
        Popup::menu(&r).show(|ui| {
            if ui.button("Export all changed songs with it...").clicked() { export(app, k, Some(x.name.clone())) }
            if ui.button("Remove from the collection").clicked() { gone::<Recipe>(app, k, &x.name) }
        });
    }
    for x in s.p.recipes.iter().filter(|x| !k.recipes.iter().any(|y| y.name.eq_ignore_ascii_case(&x.name))) {
        if line(ui, 0, &format!("+ Keep the export recipe {}", x.name), None, None, false).clicked() {
            let r = k.c.keep(&Recipe { place: None, ..x.clone() });
            app.done_with(r);
        }
    }
    if line(ui, 0, "Export all changed songs...", None, None, false).on_hover_text("Each with its own first recipe. Songs that have not changed since the last time are left alone").clicked() { export(app, k, None) }
    ui.add_space(20.0);
}

/// A theme with a small picture of its melody.
fn theme(ui: &mut Ui, x: &Theme, notes: &[Note]) -> Response {
    let r = line(ui, 0, &x.name, None, None, false);
    let b = Rect::from_min_max(pos2(r.rect.center().x + 6.0, r.rect.top() + 6.0), pos2(r.rect.right() - 16.0, r.rect.bottom() - 6.0));
    if let (Some(low), Some(high)) = (notes.iter().map(|n| n.pitch).min(), notes.iter().map(|n| n.pitch).max()) {
        let (w, h) = (b.width() / x.length.max(1.0) as f32, (b.height() - 2.0) / (high - low).max(6) as f32);
        for n in notes.iter().take(200) {
            let at = pos2(b.left() + n.start as f32 * w, b.bottom() - 2.0 - (n.pitch - low) as f32 * h);
            flat(ui.painter(), Rect::from_min_size(at, vec2((n.length as f32 * w - 1.0).max(1.5), 2.0)).intersect(b), 1.0, mix(th().accent, th().panel, 0.2));
        }
    }
    r.on_hover_text(format!("{}, {} bpm{}{}", x.key.as_deref().unwrap_or("key unknown"), text::num(x.bpm), if x.about.is_empty() { "" } else { "\n" }, x.about))
}

fn gone<T: collection::Kind>(app: &mut App, k: &Known, name: &str) {
    let r = k.c.remove::<T>(name);
    app.done_with(r);
}

impl App {
    /// Shows what went wrong, if anything did, and reads the folder again.
    pub fn done_with(&mut self, r: kanade_core::Result<()>) {
        if let Err(e) = r { self.toast(e.0, true) }
        self.read_again();
    }
}

fn export(app: &mut App, k: &Arc<Known>, recipe: Option<String>) {
    let (studio, k) = (app.studio.clone(), k.clone());
    app.work("Exporting the collection", move || {
        let Some(to) = FileDialog::new().pick_folder() else { return kanade_core::fail("") };
        studio.export_collection(&k.c, &to, recipe.as_deref(), false)
    }, |app, t| app.toast(t.trim(), t.contains("PROBLEM")));
}

fn begin_style(app: &mut App, x: Style) {
    let lists = [x.keys.join(", "), x.instruments.join(", "), x.avoid.join(", ")];
    app.shelf.style = Some((x, lists));
}

/// The window for a style sheet.
fn write_style(app: &mut App, ui: &Ui, s: &Shown) {
    let Some((mut x, mut lists)) = app.shelf.style.take() else { return };
    let (mut ok, mut no) = (false, false);
    no |= modal(ui, "style sheet", 520.0, |ui| {
        ui.heading("Style sheet");
        ui.label(RichText::new("What songs of this style keep to. Leave a line empty when it does not matter.").color(th().dim));
        ui.add_space(8.0);
        Grid::new("style").num_columns(2).spacing(vec2(14.0, 10.0)).show(ui, |ui| {
            let text = |ui: &mut Ui, name: &str, hint: &str, v: &mut String| { ui.label(name); ui.add(TextEdit::singleline(v).hint_text(hint).desired_width(340.0)); ui.end_row(); };
            text(ui, "Name", "", &mut x.name);
            text(ui, "In words", "Quiet, wide, old wood", &mut x.about);
            text(ui, "Scales", "minor, dorian, or a key such as D minor", &mut lists[0]);
            text(ui, "Instruments", "Words from their names: strings, flute", &mut lists[1]);
            text(ui, "To avoid", "Words from names: guitar, distortion", &mut lists[2]);
            span(ui, "Tempo", &mut x.tempo, [80.0, 120.0], 20.0..=400.0, " bpm");
            span(ui, "Loudness", &mut x.loudness, [-20.0, -14.0], -60.0..=0.0, " LUFS");
            ui.label("Tone");
            ui.horizontal(|ui| {
                let mut on = x.tone.is_some();
                if ui.add_enabled(on, Checkbox::new(&mut on, "Like the song it was measured from")).changed() && !on { x.tone = None }
            });
            ui.end_row();
        });
        if let Some(t) = &x.tone { ui.label(RichText::new(collection::REGIONS.iter().zip(t).map(|(r, v)| format!("{} {v:.0}", r.0)).collect::<Vec<_>>().join("   ")).size(11.0).color(th().faint)); }
        row(ui, |ui| { ok = accent(ui, "Keep"); no |= plain(ui, "Cancel"); });
    });
    if ok {
        let cut = |t: &str| t.split(',').map(str::trim).filter(|w| !w.is_empty()).map(str::to_owned).collect::<Vec<_>>();
        (x.keys, x.instruments, x.avoid) = (cut(&lists[0]), cut(&lists[1]), cut(&lists[2]));
        x.name = x.name.trim().into();
        let wrong = x.keys.iter().find(|k| Tone::parse(k).is_err() && Tone::parse(&format!("C {k}")).is_err()).cloned();
        let r = match (wrong, app.shelf_folder(s)) {
            (Some(k), _) => kanade_core::fail(format!("\"{k}\" is not a scale")),
            (_, None) => kanade_core::fail("The collection is gone"),
            (_, Some(f)) => Collection::open(&f).and_then(|c| c.keep(&x)),
        };
        if r.is_err() { app.shelf.style = Some((x, lists)) }
        app.done_with(r);
    } else if !no {
        app.shelf.style = Some((x, lists));
    }
}

/// Two numbers, or none.
fn span(ui: &mut Ui, name: &str, v: &mut Option<[f64; 2]>, start: [f64; 2], range: std::ops::RangeInclusive<f64>, unit: &str) {
    ui.label(name);
    ui.horizontal(|ui| {
        let mut on = v.is_some();
        if ui.checkbox(&mut on, "").changed() { *v = on.then_some(start) }
        if let Some([a, b]) = v {
            ui.add(DragValue::new(a).range(*range.start()..=*b).max_decimals(1).suffix(unit));
            ui.label("to");
            ui.add(DragValue::new(b).range(*a..=*range.end()).max_decimals(1).suffix(unit));
        } else { ui.label(RichText::new("does not matter").color(th().faint)); }
    });
    ui.end_row();
}
