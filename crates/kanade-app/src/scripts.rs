//! Scripts: choosing, running and writing them, and patches as text.

use std::sync::Arc;

use eframe::egui::*;
use kanade_core::{Author, EffectKind, Id, Instrument, Patch};
use kanade_studio::script::{Given, Script, correct};
use crate::files::FileDialog;
use serde_json::{Map, Value};

use crate::app::{App, Shown};
use crate::look::*;

#[derive(Default)]
pub struct Scripts {
    all: Option<Arc<Vec<Script>>>,
    /// The chosen one, what its settings are, and its text while it is written.
    now: String,
    args: Map<String, Value>,
    text: Option<String>,
    seed: u64,
    files: bool,
    running: bool,
    /// What the last run said, and whether it went well.
    said: Option<(bool, String)>,
    /// The patch that is being written: of a track or an effect, its text, and what is wrong with it.
    patch: Option<(Id, String, Option<String>)>,
    /// How the data of the song is built, while it is shown.
    shape: Option<String>,
}

impl Scripts {
    fn choose(&mut self, x: &Script) {
        self.now = x.name.clone();
        self.args = x.args.iter().map(|a| (a.name.clone(), a.value.clone())).collect();
        (self.text, self.said) = (None, None);
    }
}

pub fn show(app: &mut App, ui: &mut Ui, r: Rect, s: &Shown) {
    let t = th();
    ui.painter().rect_filled(r, 0.0, t.panel);
    if app.scripts.all.is_none() {
        let all = app.studio.scripts();
        if app.scripts.seed == 0 { app.scripts.seed = 1 }
        if !all.iter().any(|x| x.name == app.scripts.now) && let Some(x) = all.first() { app.scripts.choose(x) }
        app.scripts.all = Some(Arc::new(all));
    }
    let Some(all) = app.scripts.all.clone() else { return };
    let side = (r.width() * 0.28).clamp(120.0, 210.0);
    let (a, b) = r.split_left_right_at_x(r.left() + side);
    ui.painter().vline(a.right(), r.y_range(), Stroke::new(1.0, t.line));
    let mut left = ui.new_child(UiBuilder::new().max_rect(a.shrink2(vec2(8.0, 8.0))).id_salt("list"));
    ScrollArea::vertical().auto_shrink(false).show(&mut left, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for own in [true, false] {
            if all.iter().any(|x| x.built_in != own) { ui.add_space(4.0); ui.label(RichText::new(if own { "YOURS" } else { "FROM KANADE" }).size(10.0).family(bold()).color(t.faint)); }
            for x in all.iter().filter(|x| x.built_in != own) {
                let on = app.scripts.now == x.name;
                if ui.add_sized([ui.available_width(), 24.0], Button::selectable(on, &x.name).truncate()).on_hover_text(&x.about).clicked() && !on { app.scripts.choose(x) }
            }
        }
        ui.add_space(6.0);
        if ui.button("+ New script").clicked() {
            let name = (1..).map(|n| if n == 1 { "My script".into() } else { format!("My script {n}") }).find(|n| !all.iter().any(|x| x.name == *n)).unwrap_or_default();
            keep(app, &name, "-- What it does\n-- @track = \"\"  The track it works on\nlocal song = kanade.song()\nfor _, t in song.tracks do\n\tprint(t.id, t.name)\nend\n");
            app.scripts.text = app.studio.script(&name).ok().map(|x| x.text);
        }
    });
    let mut right = ui.new_child(UiBuilder::new().max_rect(b.shrink2(vec2(14.0, 10.0))).id_salt("one"));
    ScrollArea::vertical().auto_shrink(false).show(&mut right, |ui| if let Some(x) = all.iter().find(|x| x.name == app.scripts.now) { one(app, ui, x, s) });
}

fn keep(app: &mut App, name: &str, text: &str) {
    match app.studio.save_script(name, text) {
        Ok(()) => {
            app.scripts.all = None;
            if let Ok(x) = app.studio.script(name) {
                let old = std::mem::take(&mut app.scripts.args);
                app.scripts.choose(&x);
                // What was set stays set where the script still asks for it.
                for (k, v) in old { if let Some(slot) = app.scripts.args.get_mut(&k) { *slot = v } }
            }
        }
        Err(e) => app.toast(e.0, true),
    }
}

fn one(app: &mut App, ui: &mut Ui, x: &Script, s: &Shown) {
    let t = th();
    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
    ui.label(RichText::new(&x.name).size(16.0).family(bold()));
    if !x.about.is_empty() { ui.add(Label::new(RichText::new(&x.about).color(t.dim)).wrap()); }
    Grid::new("args").num_columns(2).spacing(vec2(14.0, 6.0)).show(ui, |ui| for a in &x.args {
        let mut name = a.name.clone();
        if let Some(c) = name.get_mut(0..1) { c.make_ascii_uppercase() }
        ui.label(name).on_hover_text(&a.about);
        ui.horizontal(|ui| {
            let v = app.scripts.args.entry(a.name.clone()).or_insert(a.value.clone());
            if argument(ui, a.name.as_str(), v, s) {
                let name = a.name.clone();
                app.work("Choosing", || FileDialog::new().add_filter("Sound", &["wav", "flac", "ogg", "mp3", "m4a"]).save_file().ok_or(kanade_core::Error(String::new())), move |app, f| { app.scripts.args.insert(name, f.to_string_lossy().into_owned().into()); });
            }
            ui.label(RichText::new(&a.about).size(11.5).color(t.faint));
        });
        ui.end_row();
    });
    ui.horizontal(|ui| {
        let busy = app.scripts.running;
        if ui.add_enabled(!busy, Button::new(RichText::new(if busy { "Running..." } else { "Run" }).color(t.on_accent).family(bold())).fill(t.accent).min_size(vec2(76.0, 28.0))).on_hover_text("All it does is one step that you can undo with Ctrl+Z").clicked() { run(app, x, s) }
        if x.text.contains("math.random") {
            ui.label(RichText::new("Chance").color(t.dim)).on_hover_text("The same number gives the same result. Try others until you like one");
            ui.add(DragValue::new(&mut app.scripts.seed).range(1..=999_999));
            if ui.button("Another").on_hover_text("Undo is not needed first if the script replaces its own work").clicked() { app.scripts.seed += 1; run(app, x, s) }
        }
        ui.checkbox(&mut app.scripts.files, "May use files").on_hover_text("Only allow this for scripts that you trust");
    });
    if let Some((good, said)) = &app.scripts.said {
        Frame::new().fill(t.well).corner_radius(6).inner_margin(8).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(Label::new(RichText::new(said).size(12.0).color(if *good { t.text } else { BAD })).wrap().selectable(true));
        });
    }
    ui.add_space(4.0);
    let text = app.scripts.text.clone();
    ui.horizontal(|ui| match &text {
        None => {
            if ui.button(if x.built_in { "Make a copy to change" } else { "Edit" }).clicked() {
                if x.built_in {
                    let name = format!("{} mine", x.name);
                    keep(app, &name, &x.text);
                }
                app.scripts.text = Some(x.text.clone());
            }
            if !x.built_in && ui.button("Remove").clicked() {
                if let Err(e) = app.studio.remove_script(&x.name) { app.toast(e.0, true) }
                app.scripts.all = None;
            }
            ui.label(RichText::new("Your assistant can also write scripts for you").size(11.5).color(t.faint));
        }
        Some(text) => {
            if ui.button("Save").on_hover_text("Ctrl+S in the text").clicked() { keep(app, &x.name, text) }
            if ui.button("Cancel").clicked() { app.scripts.text = None }
            if ui.button("How a song is built").on_hover_text("The names of everything that kanade.song() gives, with examples from this song").clicked() {
                match kanade_studio::shape::of_song(&s.p) { Ok(t) => app.scripts.shape = Some(t), Err(e) => app.toast(e.0, true) }
            }
        }
    });
    if let Some(x) = &app.scripts.shape {
        let mut open = true;
        Window::new("How a song is built").open(&mut open).default_size(vec2(640.0, 520.0)).default_pos(ui.ctx().content_rect().center() - vec2(320.0, 280.0)).collapsible(false).show(ui.ctx(), |ui| {
            ScrollArea::both().auto_shrink(false).show(ui, |ui| ui.add(Label::new(RichText::new(x.as_str()).monospace().size(12.0)).selectable(true).extend()));
        });
        if !open { app.scripts.shape = None }
    }
    match &mut app.scripts.text {
        Some(text) => {
            let e = ui.add(TextEdit::multiline(text).code_editor().desired_rows(16).desired_width(f32::INFINITY));
            let wrong = correct(&x.name, text).err();
            if e.has_focus() && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S)) && wrong.is_none() { let text = text.clone(); keep(app, &x.name, &text); app.scripts.text = Some(text); }
            if let Some(e) = wrong { ui.label(RichText::new(e.0).size(12.0).color(BAD)); }
        }
        None => { CollapsingHeader::new("How it is made").id_salt("text").show(ui, |ui| ui.add(Label::new(RichText::new(&x.text).monospace().size(11.5).color(t.dim)).wrap().selectable(true))); }
    }
}

/// A field that fits the value. Tracks and patterns are chosen from those that are there.
/// True when a file is to be chosen.
fn argument(ui: &mut Ui, name: &str, v: &mut Value, s: &Shown) -> bool {
    let choose = |ui: &mut Ui, v: &mut Value, all: Vec<String>| {
        if v.as_str().is_none_or(|x| !all.iter().any(|n| n == x)) { *v = all.first().cloned().unwrap_or_default().into() }
        ComboBox::from_id_salt(("arg", name)).selected_text(v.as_str().unwrap_or("")).width(170.0).show_ui(ui, |ui| for n in all {
            if ui.selectable_label(v.as_str() == Some(&n), &n).clicked() { *v = n.into() }
        });
    };
    match (name, &mut *v) {
        ("track", _) => choose(ui, v, s.p.rows().map(|t| t.name.clone()).collect()),
        ("pattern", _) => choose(ui, v, s.p.patterns.iter().map(|q| q.name.clone()).collect()),
        (_, Value::Bool(b)) => { ui.checkbox(b, ""); }
        (_, Value::Number(n)) => {
            let whole = !n.is_f64();
            let mut x = n.as_f64().unwrap_or(0.0);
            let drag = DragValue::new(&mut x).speed(if whole { 0.1 } else { 0.01 });
            if ui.add(if whole { drag.max_decimals(3) } else { drag }).changed() { *v = if x.fract() == 0.0 && whole { (x as i64).into() } else { x.into() } }
        }
        (_, v) => {
            let mut x = v.as_str().map_or_else(|| v.to_string(), str::to_owned);
            if ui.add(TextEdit::singleline(&mut x).desired_width(170.0)).changed() { *v = x.clone().into() }
            if name == "path" { return ui.button("Choose...").clicked() }
        }
    }
    false
}

fn run(app: &mut App, x: &Script, s: &Shown) {
    let given = Given { args: app.scripts.args.clone(), seed: app.scripts.seed.max(1), files: app.scripts.files, memory: None };
    let (studio, song, name) = (app.studio.clone(), s.id, x.name.clone());
    let text = app.scripts.text.clone().unwrap_or(x.text.clone());
    app.scripts.running = true;
    let label = format!("Script {name}");
    app.work(&label, move || Ok(studio.run_script(&Author::User, Some(song), &name, &text, &given)), |app, r| {
        app.scripts.running = false;
        app.scripts.said = Some(match r { Ok(r) => (true, r.text), Err(e) => (false, e.0) });
    });
}

/// Opens a patch as text.
pub fn write(app: &mut App, owner: Id, x: &Patch) {
    app.scripts.patch = Some((owner, serde_json::to_string_pretty(x).unwrap_or_default(), None));
}

pub fn window(app: &mut App, ctx: &Context, s: &Shown) {
    let Some((owner, mut text, mut wrong)) = app.scripts.patch.take() else { return };
    let s = &app.on(s, owner);
    let effect = s.p.effects().any(|e| e.id == owner);
    if !effect && s.p.track(owner).is_err() { return }
    let (mut open, mut done) = (true, false);
    Window::new("How this sound is made").open(&mut open).default_width(620.0).default_height(480.0).default_pos(ctx.content_rect().center() - vec2(310.0, 260.0)).collapsible(false).show(ctx, |ui| {
        ui.add(Label::new(RichText::new(if effect { "Parts and the formulas between them. `left`, `right` and `input` are the sound that comes in." } else { "Parts and the formulas between them. `hz` is the note, `velocity` how hard it is played, `gate` 1 while the key is held." }).size(12.0).color(th().dim)).wrap());
        ScrollArea::vertical().max_height((ui.available_height() - 60.0).max(120.0)).show(ui, |ui| if ui.add(TextEdit::multiline(&mut text).code_editor().desired_rows(20).desired_width(f32::INFINITY)).changed() { wrong = None });
        if let Some(e) = &wrong { ui.add(Label::new(RichText::new(e).size(12.0).color(BAD)).wrap()); }
        ui.horizontal(|ui| {
            if ui.button("Use it").clicked() {
                match serde_json::from_str::<Patch>(&text).map_err(|e| e.to_string()).and_then(|x| x.program(effect).map(|_| x).map_err(|e| e.0)) {
                    Err(e) => wrong = Some(e),
                    Ok(x) => {
                        wrong = None;
                        app.edit(s, "Change a patch", |p| { if effect { p.effect_mut(owner)?.kind = Arc::new(EffectKind::Patch(x)) } else { *p.sound_mut(owner)? = Instrument::Patch(x) } Ok(()) });
                    }
                }
            }
            if ui.button("Close").clicked() { done = true }
        });
    });
    if open && !done { app.scripts.patch = Some((owner, text, wrong)) }
}
