//! Extensions in the window: their panels, their pages in the settings, what they may do, and the programs they fetch.
//! An extension describes its panel once, and Kanade draws that; it is only asked again when something happens in it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, *};
use kanade_core::extension::{self, Extension, Wants};
use kanade_core::{Author, SongId};
use kanade_studio::desks::{Arrival, Face, Item, Kept, Told};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};

use crate::app::{App, Shown, Tab};
use crate::dialogs::{accent, modal, plain, row};
use crate::look::*;

/// Names live as long as the window, so that parts of it can be named by them.
pub fn lasting(s: &str) -> &'static str {
    static ALL: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(x) = all.get(s) { return x }
    let x: &'static str = Box::leak(s.to_owned().into_boxed_str());
    all.insert(x);
    x
}

/// The name of an extension with a panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct Name(pub &'static str);
impl<'de> Deserialize<'de> for Name {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self(lasting(&String::deserialize(d)?)))
    }
}
impl Name {
    pub fn title(self) -> &'static str {
        extension::find(self.0).map_or(self.0, |e| lasting(&e.about.title()))
    }
}

/// What the window knows about an extension, as of some revision of its panel.
struct Known {
    revision: u64,
    face: Face,
    kept: Kept,
    shown: Map<String, Value>,
    decided: bool,
}

#[derive(Default)]
pub struct Panels {
    known: HashMap<String, Arc<Known>>,
    /// Those that were told that they are shown.
    opened: HashSet<String>,
    /// Ticks in the question what an extension may do.
    ticks: HashMap<String, Wants>,
    /// Programs that the user was asked about.
    asked: HashSet<PathBuf>,
}

pub fn with_panels() -> Vec<Name> {
    extension::all().iter().filter(|e| e.about.panel && here(e)).map(|e| Name(lasting(&e.about.name))).collect()
}
/// Installed or shipped, and not only borrowed from a song.
fn here(e: &Extension) -> bool {
    e.file.is_some() || kanade_studio::ready::comes_with_kanade(e)
}

enum Act {
    Fill(String, Value),
    Press(String),
}

/// Tells an extension something, away from the window.
fn tell(app: &mut App, name: &str, song: Option<SongId>, press: Option<String>, set: Vec<String>) {
    let (studio, n, ctx) = (app.studio.clone(), name.to_owned(), app.ctx.clone());
    match press {
        // What it does may take long, so it is listed with all other work and can be stopped there.
        Some(id) => {
            let title = Name(lasting(name)).title();
            app.work(title, move || { let _ = studio.tell_desk(&n, Told::Press(&id), song); Ok(()) }, |_, _| ())
        }
        None => { std::thread::spawn(move || {
            if set.is_empty() { let _ = studio.tell_desk(&n, Told::Open, song); }
            for id in set { let _ = studio.tell_desk(&n, Told::Set(&id), song); }
            ctx.request_repaint();
        }); }
    }
}

/// The present state of an extension, which is started if it was not yet.
fn known(app: &mut App, e: &Extension, song: Option<SongId>) -> Option<Arc<Known>> {
    let name = &e.about.name;
    let d = match app.studio.desk(name) { Ok(d) => d, Err(_) => return None };
    if app.panels.opened.insert(name.clone()) && d.revision.load(Relaxed) == 1 { tell(app, name, song, None, vec![]) }
    let revision = d.revision.load(Relaxed);
    if let Some(k) = app.panels.known.get(name) && k.revision == revision { return Some(k.clone()) }
    let (face, hear) = { let mut f = d.face.lock().unwrap_or_else(|e| e.into_inner()); let hear = f.hear.take(); (f.clone(), hear) };
    if let Some(f) = hear { app.listen_at(f, 0.0) }
    let kept = app.studio.kept_of(e);
    let k = Arc::new(Known { revision, shown: app.studio.shown_settings(&d, &kept), decided: app.studio.decided(e), face, kept });
    app.panels.known.insert(name.clone(), k.clone());
    Some(k)
}

/// Something was installed or removed.
pub fn forget(app: &mut App, name: &str) {
    app.panels.known.remove(name);
    app.panels.opened.remove(name);
    app.panels.ticks.remove(name);
}

/// The panel of an extension as a part of the window.
pub fn show(app: &mut App, ui: &mut Ui, rect: Rect, s: &Shown, name: Name) {
    let t = th();
    ui.painter().rect_filled(rect, 0.0, t.panel);
    // Lines that run across a wide window are hard to read.
    let mut inner = rect.shrink2(vec2(14.0, 10.0));
    inner.set_width(inner.width().min(760.0));
    let mut ui = ui.new_child(UiBuilder::new().max_rect(inner));
    let ui = &mut ui;
    let known = extension::find(name.0).and_then(|e| Some((known(app, &e, Some(s.id))?, e)));
    let Some((k, e)) = known else {
        ui.label(RichText::new(format!("The extension {} is not installed.", name.0)).color(t.dim));
        return;
    };
    let busy = app.studio.desk(name.0).is_ok_and(|d| d.busy.load(Relaxed) > 0);
    ui.ctx().request_repaint_after(Duration::from_millis(if busy { 100 } else { 500 }));
    if !k.decided && !e.about.wants.nothing() {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| question(app, ui, &e, Some(s.id)));
        return;
    }
    let mut acts = vec![];
    ScrollArea::vertical().id_salt(name).auto_shrink(false).show(ui, |ui| {
        if let Some(w) = &k.face.wrong {
            ui.add(Label::new(RichText::new(format!("It stopped: {w}")).color(WARM)).wrap());
            if ui.button("Start it again").clicked() { tell(app, name.0, Some(s.id), None, vec![]) }
        }
        if k.face.panel.is_empty() && k.face.wrong.is_none() { ui.label(RichText::new("One moment...").color(t.dim)); }
        items(ui, &k.face.panel, &k.face.fields, false, &mut acts);
    });
    carry_out(app, name.0, Some(s.id), acts, false);
}

/// Asks what an extension may do, before it does anything.
fn question(app: &mut App, ui: &mut Ui, e: &Extension, song: Option<SongId>) {
    let t = th();
    let name = &e.about.name;
    ui.label(RichText::new(e.about.title()).family(bold()).size(17.0));
    ui.add(Label::new(RichText::new(&e.about.about).color(t.dim)).wrap());
    ui.add_space(8.0);
    ui.label("It would like to:");
    let mut may = app.panels.ticks.get(name).cloned().unwrap_or_else(|| e.about.wants.clone());
    for (key, what) in e.about.wants.list() {
        let mut on = may.list().iter().any(|x| x.0 == key);
        if ui.checkbox(&mut on, what).changed() { may.set(&key, on) }
    }
    ui.add_space(4.0);
    ui.add(Label::new(RichText::new("It can do nothing else on your computer. You can change this later under Settings, Extensions.").color(t.faint).size(12.0)).wrap());
    ui.add_space(8.0);
    app.panels.ticks.insert(name.clone(), may.clone());
    ui.horizontal(|ui| {
        let yes = accent(ui, "Allow what is ticked");
        if yes || plain(ui, "Allow nothing") { allow(app, name, if yes { may } else { Wants::default() }, song) }
    });
}

fn allow(app: &mut App, name: &str, may: Wants, song: Option<SongId>) {
    match app.studio.allow(name, may, &Author::User) { Ok(()) => tell(app, name, song, None, vec![]), Err(e) => app.toast(e.0, true) }
    app.panels.ticks.remove(name);
}

/// Fields first, so that a button finds what was typed just before.
fn carry_out(app: &mut App, name: &str, song: Option<SongId>, acts: Vec<Act>, setting: bool) {
    let (mut set, mut press) = (vec![], None);
    for a in acts {
        match a {
            Act::Press(id) => press = Some(id),
            Act::Fill(id, v) => match app.studio.fill(name, &id, v, setting) { Ok(yes) => if setting { set.push(id) } else if yes { press.get_or_insert(id); }, Err(e) => app.toast(e.0, true) },
        }
    }
    if !set.is_empty() { tell(app, name, song, None, set) }
    if press.is_some() { tell(app, name, song, press, vec![]) }
}

/// Draws what an extension has described. In the settings, what is typed counts when it is finished, not with each letter.
fn items(ui: &mut Ui, l: &[Item], values: &Map<String, Value>, setting: bool, acts: &mut Vec<Act>) {
    let t = th();
    let named = |ui: &mut Ui, l: &str| if !l.is_empty() { ui.label(RichText::new(l).family(bold())); };
    for i in l {
        match i {
            Item::Heading { text } => { ui.add_space(4.0); ui.label(RichText::new(text).family(bold()).size(16.0)); }
            Item::Text { text, quiet } => { let r = RichText::new(text); ui.add(Label::new(if *quiet { r.color(t.dim).size(12.0) } else { r }).wrap()); }
            Item::Line => { ui.separator(); }
            Item::Progress { value } => { ui.add(ProgressBar::new(value.clamp(0.0, 1.0)).show_percentage()); }
            Item::Link { label, url } => { ui.hyperlink_to(label, url).on_hover_text(url); }
            Item::Button { id, label, main, hint, off } => {
                let b = if *main { Button::new(RichText::new(label).color(t.on_accent).family(bold())).fill(t.accent) } else { Button::new(label) };
                let r = ui.add_enabled(!off, b.min_size(vec2(64.0, 26.0)));
                if r.clicked() { acts.push(Act::Press(id.clone())) }
                if !hint.is_empty() { r.on_hover_text(hint); }
            }
            Item::Check { id, label, .. } => {
                let mut on = values.get(id).and_then(Value::as_bool).unwrap_or(false);
                if ui.checkbox(&mut on, label).changed() { acts.push(Act::Fill(id.clone(), json!(on))) }
            }
            Item::Choice { id, label, options, .. } => {
                named(ui, label);
                let now = values.get(id).and_then(Value::as_str).unwrap_or("");
                ComboBox::from_id_salt(("choice", id)).width(ui.available_width().min(320.0)).selected_text(now).show_ui(ui, |ui| for o in options {
                    if ui.selectable_label(o == now, o).clicked() && o != now { acts.push(Act::Fill(id.clone(), json!(o))) }
                });
            }
            Item::Slider { id, label, low, high, .. } => {
                named(ui, label);
                let at = ui.scope_id().with(("slider", id));
                let mut v = ui.data(|d| d.get_temp::<f64>(at)).or_else(|| values.get(id).and_then(Value::as_f64)).unwrap_or(*low);
                let r = ui.add(Slider::new(&mut v, *low..=*high));
                if r.changed() { ui.data_mut(|d| { d.insert_temp(at, v); }) }
                if (r.changed() && !r.dragged()) || r.drag_stopped() { acts.push(Act::Fill(id.clone(), json!(v))); ui.data_mut(|d| d.remove::<f64>(at)) }
            }
            Item::Field { id, label, hint, secret, .. } => {
                named(ui, label);
                let at = ui.scope_id().with(("field", id));
                let kept = values.get(id).and_then(Value::as_str).unwrap_or("");
                let mut text = ui.data(|d| d.get_temp::<String>(at)).unwrap_or_else(|| if *secret { String::new() } else { kept.to_owned() });
                let hint = if *secret && !kept.is_empty() { "Kept safely by Windows. Type to replace it" } else { hint };
                let width = ui.available_width().min(360.0);
                let r = ui.add(TextEdit::singleline(&mut text).password(*secret).hint_text(hint).desired_width(width));
                if r.changed() {
                    if setting { ui.data_mut(|d| { d.insert_temp(at, text.clone()); }) } else { acts.push(Act::Fill(id.clone(), json!(text))) }
                }
                if r.lost_focus() {
                    if setting && ui.data(|d| d.get_temp::<String>(at)).is_some() {
                        ui.data_mut(|d| d.remove::<String>(at));
                        if text != kept && !(*secret && text.is_empty()) { acts.push(Act::Fill(id.clone(), json!(text))) }
                    }
                    if !setting && ui.input(|i| i.key_pressed(egui::Key::Enter)) { acts.push(Act::Press(id.clone())) }
                }
                if *secret && !kept.is_empty() && ui.small_button("Forget it").clicked() { acts.push(Act::Fill(id.clone(), json!(""))) }
            }
            Item::Row { items: l } => { ui.horizontal_wrapped(|ui| items(ui, l, values, setting, acts)); }
            Item::Card { items: l } => {
                Frame::new().fill(t.raised).corner_radius(8).inner_margin(10).stroke(Stroke::new(1.0, t.line)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    items(ui, l, values, setting, acts)
                });
            }
        }
    }
}

/// Those with a page of their own in the settings.
pub fn with_pages() -> Vec<Arc<Extension>> {
    extension::all().into_iter().filter(|e| here(e) && (e.about.desk() || e.file.is_some())).collect()
}

/// All extensions, and what holds for all of them.
pub fn overview(app: &mut App, ui: &mut Ui, no_installs: &mut bool) {
    let t = th();
    if ui.button("Install an extension...").on_hover_text("A WebAssembly file (.wasm). It can do nothing on your computer but what you allow it").clicked() { crate::browser::ask_extension(app) }
    let mut may = !*no_installs;
    if ui.checkbox(&mut may, "Assistants may install extensions and models, and allow them things").changed() { *no_installs = !may }
    ui.add_space(8.0);
    let waiting = app.studio.desks.arrivals.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if !waiting.is_empty() { ui.label(RichText::new("Programs that were fetched").family(bold())); }
    for a in waiting { card(ui, |ui| { ui.label(RichText::new(&a.title).family(bold())); arrival_buttons(app, ui, &a, false); }) }
    for e in extension::all() {
        card(ui, |ui| {
            ui.label(RichText::new(e.about.title()).family(bold()));
            ui.add(Label::new(&e.about.about).wrap());
            let from = if kanade_studio::ready::comes_with_kanade(&e) { "Comes with Kanade" } else if e.file.is_some() { "Installed" } else { "Came with a song" };
            let brings: Vec<&str> = [(e.about.sound, "a node for the sound editor"), (e.about.panel, "a panel"), (e.about.settings, "settings")].iter().filter(|x| x.0).map(|x| x.1).collect();
            ui.label(RichText::new(format!("{from}. Brings {}", brings.join(" and "))).color(t.faint).size(12.0));
            if e.about.panel && here(&e) && ui.button("Open its panel").clicked() { open(app, &e.about.name) }
        });
    }
    ui.add_space(6.0);
    ui.label(RichText::new("What they fetch lies in").color(t.faint).size(12.0));
    ui.add(Label::new(RichText::new(app.studio.downloads.display().to_string()).size(12.0)).truncate().selectable(true));
}

fn card(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let t = th();
    Frame::new().fill(lift(t.raised, 5)).corner_radius(8).inner_margin(10).stroke(Stroke::new(1.0, t.line)).show(ui, |ui| { ui.set_width(ui.available_width()); content(ui) });
    ui.add_space(4.0);
}

/// Shows its panel, beside a closed dialog.
pub fn open(app: &mut App, name: &str) {
    app.dialogs.settings = false;
    match app.shown() { Some(s) => app.view(&s).tab = Some(Tab::Extension(Name(lasting(name)))), None => app.toast("Open a song first. Panels lie beside it", false) }
}

/// The page of one extension: what it may do, and the settings that it has described.
pub fn page(app: &mut App, ui: &mut Ui, name: &str) {
    let t = th();
    let Some(e) = extension::find(name) else { app.dialogs.extension = None; return };
    let song = app.shown().map(|s| s.id);
    let line: Vec<String> = [&e.about.author, &e.about.licence].iter().filter(|x| !x.is_empty()).map(|x| x.to_string()).collect();
    if !line.is_empty() { ui.label(RichText::new(line.join(", ")).color(t.faint).size(12.0)); ui.add_space(6.0); }
    if let Some(k) = known(app, &e, song) {
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        if let Some(w) = &k.face.wrong { ui.add(Label::new(RichText::new(format!("It stopped: {w}")).color(WARM)).wrap()); }
        let mut acts = vec![];
        ui.push_id(name, |ui| items(ui, &k.face.settings, &k.shown, true, &mut acts));
        carry_out(app, name, song, acts, true);
        if !e.about.wants.nothing() {
            ui.add_space(10.0);
            ui.label(RichText::new("What it may do").family(bold()));
            for (key, what) in e.about.wants.list() {
                let mut may = k.kept.may.clone();
                let mut on = may.list().iter().any(|x| x.0 == key);
                if ui.checkbox(&mut on, what).changed() { may.set(&key, on); allow(app, name, may, song) }
            }
            if !k.kept.by.is_empty() && k.kept.by != Author::User.to_string() && k.decided { ui.label(RichText::new(format!("Decided by {}", k.kept.by)).color(t.faint).size(12.0)); }
        }
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if e.about.panel && ui.button("Open its panel").clicked() { open(app, name) }
        if e.file.is_some() && ui.button("Remove it").on_hover_text("With its settings, its keys and its own files. Sounds and programs it fetched stay").clicked() {
            match app.studio.uninstall(name) { Ok(()) => { forget(app, name); app.dialogs.extension = None } Err(e) => app.toast(e.0, true) }
        }
    });
}

/// Asks once about each program that has arrived. Only here can one be started: assistants and extensions have no way to it.
pub fn arrivals(app: &mut App, ui: &Ui) {
    let next = app.studio.desks.arrivals.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|a| !app.panels.asked.contains(&a.file)).cloned();
    let Some(a) = next else { return };
    let t = th();
    let closed = modal(ui, "arrival", 440.0, |ui| {
        ui.heading(format!("{} is here", a.title));
        ui.add_space(8.0);
        for (what, x) in [("Fetched by", &a.by), ("From", &a.site), ("Made by", &a.maker), ("Licence", &a.licence)] { if !x.is_empty() { ui.label(format!("{what} {x}")); } }
        ui.add_space(6.0);
        ui.add(Label::new(RichText::new(if archive(&a.file) { "It is an archive with plugins. A plugin is a program: it can do on your computer whatever you can. Kanade has not checked it, so only add it if you trust its makers." } else { "It is an installer, a program that can do on your computer whatever you can. Kanade has not checked it, so only start it if you trust its makers." }).color(t.dim)).wrap());
        row(ui, |ui| arrival_buttons(app, ui, &a, true));
    });
    if closed { app.panels.asked.insert(a.file); }
}
fn archive(f: &Path) -> bool {
    f.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}
fn arrival_buttons(app: &mut App, ui: &mut Ui, a: &Arrival, asking: bool) {
    let done = |app: &mut App, gone: bool| {
        app.panels.asked.insert(a.file.clone());
        if gone { app.studio.desks.arrivals.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| x != a) }
    };
    let go = |ui: &mut Ui| {
        let text = if archive(&a.file) { "Add its plugins" } else { "Start the installer" };
        if asking { accent(ui, text) } else { ui.button(text).clicked() }
    };
    let mut content = |ui: &mut Ui| {
        if go(ui) {
            if archive(&a.file) {
                let (studio, x) = (app.studio.clone(), a.clone());
                app.work("Adding plugins", move || studio.take_plugins(&x), |app, at| { app.browser.look_again(); app.toast(format!("Its plugins are in the browser now, and lie in {}", at.display()), false) });
            } else {
                match crate::files::launch(&a.file) { Ok(()) => app.toast("When the installer is finished, open the Plugins of the browser and let Kanade look again", false), Err(e) => app.toast(e.0, true) }
            }
            done(app, true);
        }
        if ui.button("Show the file").clicked() { crate::files::reveal(&a.file); done(app, false) }
        if asking && ui.button("Not now").clicked() { done(app, false) }
        if !asking && ui.button("Forget it").on_hover_text("Deletes the file").clicked() { let _ = std::fs::remove_file(&a.file); done(app, true) }
    };
    if asking { content(ui) } else { ui.horizontal(content); }
}
