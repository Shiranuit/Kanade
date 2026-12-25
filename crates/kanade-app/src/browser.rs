//! Plugins and sound folders to take things from.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use eframe::egui::*;
use kanade_core::{Instrument, Synth};
use kanade_studio::mapping;

use crate::files::FileDialog;
use crate::app::{App, Shown};
use crate::look::*;
use crate::sound;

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
    hide_plugins: bool,
}

impl Browser {
    pub fn plugins(&self) -> Vec<(String, PathBuf)> {
        if cfg!(test) {
            return vec![];
        }
        static LIST: OnceLock<Vec<(String, PathBuf)>> = OnceLock::new();
        LIST.get_or_init(kanade_plugins::installed).clone()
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
        ui.add(TextEdit::singleline(&mut search).frame(Frame::NONE).hint_text("Search sounds").desired_width(f32::INFINITY).margin(vec2(2.0, 4.0)));
    });
    if search != app.browser.search {
        app.browser.search = search.clone();
        app.browser.found = None;
    }
    let words: Vec<String> = search.to_lowercase().split_whitespace().map(str::to_owned).collect();
    if words.iter().any(|w| w.len() > 1) && app.browser.found.is_none() {
        app.browser.found = Some((search.clone(), vec![]));
        let (folders, text) = (app.settings.folders.clone(), search.clone());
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
        head(ui, "SOUNDS", None);
        if let (false, Some((_, list))) = (words.is_empty(), app.browser.found.clone()) {
            for f in list { file(app, ui, &f, 0, s) }
        } else {
            for f in app.settings.folders.clone() { folder(app, ui, &f, 0, s, true) }
        }
        ui.add_space(6.0);
        if line(ui, 0, "+ Add a folder...", None, None, false).clicked() {
            app.work("Choosing", || FileDialog::new().pick_folder().ok_or(kanade_core::Error(String::new())), |app, f| {
                if !app.settings.folders.contains(&f) { app.settings.folders.push(f.clone()) }
                app.browser.open.insert(f);
                app.save_settings();
            });
        }
        ui.add_space(12.0);
        let hidden = app.browser.hide_plugins && words.is_empty();
        if head(ui, "INSTRUMENTS AND PLUGINS", Some(!hidden)) { app.browser.hide_plugins = !app.browser.hide_plugins }
        if !hidden {
            if hit("Kanade synth") && line(ui, 0, "Kanade synth", Some(t.accent), None, false).clicked() { sound::add(app, s, "Synth", Instrument::Synth(Synth::default())) }
            for (name, path) in app.browser.plugins() {
                if !hit(&name) { continue; }
                let x = line(ui, 0, &name, Some(Color32::from_rgb(104, 168, 232)), None, false);
                let x = x.on_hover_text("Double-click to add as an instrument. Right-click to add as an effect");
                if x.double_clicked() { sound::add_plugin(app, s, name.clone(), path.clone()) }
                x.context_menu(|ui| {
                    if ui.button("Add as an instrument").clicked() { sound::add_plugin(app, s, name.clone(), path.clone()); ui.close(); }
                    let strip = app.view(s).strip;
                    let on = s.p.mixer_track(strip).map_or("Master", |m| m.name.as_str()).to_owned();
                    if ui.button(format!("Add as an effect on {on}")).clicked() {
                        let kind = kanade_core::EffectKind::Plugin(kanade_core::PluginRef { path: path.clone(), class: String::new(), name: name.clone(), state: Default::default() });
                        if let Some(id) = app.edit(s, &format!("Add {name}"), |p| p.add_effect(strip, kind, None)) { let v = app.view(s); (v.effect, v.tab) = (Some(id), crate::app::Tab::Mixer); }
                        ui.close();
                    }
                });
            }
        }
        ui.add_space(20.0);
    });
}

fn head(ui: &mut Ui, text: &str, open: Option<bool>) -> bool {
    let (r, x) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    let t = th();
    label(ui.painter(), text, r.left_center() + vec2(16.0, 0.0), Align2::LEFT_CENTER, 10.0, true, if x.hovered() && open.is_some() { t.dim } else { t.faint }, r.width() - 40.0);
    if let Some(o) = open { arrow(ui.painter(), r.right_center() - vec2(18.0, 0.0), o, t.faint) }
    x.clicked()
}

fn arrow(p: &Painter, c: Pos2, open: bool, color: Color32) {
    triangle(p, if open { [c + vec2(-4.0, -2.0), c + vec2(4.0, -2.0), c + vec2(0.0, 3.0)] } else { [c + vec2(-2.0, -4.0), c + vec2(3.0, 0.0), c + vec2(-2.0, 4.0)] }, color);
}

fn line(ui: &mut Ui, depth: usize, text: &str, mark: Option<Color32>, open: Option<bool>, on: bool) -> Response {
    let (r, x) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::click_and_drag());
    if !ui.is_rect_visible(r) { return x }
    let t = th();
    let p = ui.painter();
    let q = r.shrink2(vec2(8.0, 0.5));
    if on { plate(p, q, 6.0, mix(t.accent, t.bg, 0.74), mix(t.accent, t.bg, 0.78), Some(mix(t.accent, t.bg, 0.5))) } else if x.hovered() { flat(p, q, 6.0, lift(t.panel, 12)) }
    let mut left = q.left() + 10.0 + depth as f32 * 12.0;
    if let Some(o) = open { arrow(p, pos2(left + 3.0, r.center().y), o, t.dim); left += 14.0; }
    if let Some(c) = mark { flat(p, Rect::from_center_size(pos2(left + 3.5, r.center().y), Vec2::splat(7.0)), 2.0, c); left += 16.0; }
    label(p, text, pos2(left, r.center().y), Align2::LEFT_CENTER, 12.5, false, if on || x.hovered() { t.text } else { mix(t.text, t.dim, 0.45) }, q.right() - left - 6.0);
    x
}

fn folder(app: &mut App, ui: &mut Ui, f: &Path, depth: usize, s: &Shown, root: bool) {
    let open = app.browser.open.contains(f);
    let x = line(ui, depth, &f.file_name().unwrap_or_default().to_string_lossy(), None, Some(open), false);
    if x.clicked() && !app.browser.open.remove(f) { app.browser.open.insert(f.to_owned()); }
    x.context_menu(|ui| {
        if ui.button("Make an instrument of these recordings").on_hover_text("Reads the notes from the file names").clicked() { sound::add_folder(app, s, f.to_owned()); ui.close(); }
        if ui.button("Read again").clicked() { app.browser.lists.retain(|k, _| !k.starts_with(f)); ui.close(); }
        if root && ui.button("Take out of the list").clicked() { app.settings.folders.retain(|x| x != f); app.save_settings(); ui.close(); }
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
        if x.on_hover_text("Double-click to add").double_clicked() { sound::add_font(app, s, f.to_owned()) }
        return;
    }
    x.dnd_set_drag_payload(f.to_owned());
    if x.clicked() { app.listen_to(f.to_owned()) }
    x.context_menu(|ui| {
        if ui.button("Place at the playhead").clicked() { crate::timeline::place_recording(app, s, f.to_owned(), s.status.beat, usize::MAX); ui.close(); }
        if ui.button("Make a drum of it").clicked() {
            let name = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            sound::add(app, s, &name, Instrument::Sampler { zones: mapping::drums(&[f.to_owned()], 36), envelope: Default::default() });
            ui.close();
        }
    });
}
