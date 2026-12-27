//! Questions the window asks: names, export, and what to do with unsaved work.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use eframe::egui::*;
use kanade_core::{Echo, Id, Recipe, SongId, Stretch};

use crate::files::FileDialog;
use crate::app::{App, Shown};
use crate::look::*;
use kanade_studio::collection::Collection;

pub enum Rename {
    Track(Id, String),
    Layer(Id, String),
    Scene(Id, String),
    Run(Id, String),
    Pattern(Id, String),
    Marker(f64, String),
    Order(Id, String),
    Collection(Collection, String),
    /// Keep a pattern or the sound of a track in a collection, under this name.
    Theme(Collection, Id, String),
    Sound(Collection, Id, String),
    /// Keep the song as a version, under this name.
    Keep(String),
    Version(Id, String),
    /// One of the alternatives of a place.
    Alternative(Id, usize, String),
}

#[derive(Default)]
pub struct Dialogs {
    pub settings: bool,
    /// Which group of them is shown.
    pub group: usize,
    /// The extension whose page is shown, below all others.
    pub extension: Option<String>,
    devices: Option<(Vec<String>, Vec<String>)>,
    /// The models that are known or installed. Asked for when the page opens.
    models: Option<Vec<kanade_studio::models::Model>>,
    /// Those that are on their way.
    fetching: Vec<String>,
    pub rename: Option<Rename>,
    pub closing: Option<SongId>,
    pub recover: Vec<PathBuf>,
    export: Option<Exporting>,
    details: Option<(String, String, String, u32)>,
    leaving: bool,
    leave: bool,
    /// A collection of recordings the user is asked about, and why.
    /// Where FL Studio is. Looked for when the page that tells it is opened.
    pub fl_studio: Option<Option<std::path::PathBuf>>,
    pub offer: Option<(String, String)>,
}

struct Exporting {
    /// What the dialog shows, kept or not.
    r: Recipe,
    /// The name being given to it.
    keep: Option<String>,
    /// The button was pressed.
    go: bool,
    progress: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    running: bool,
    result: Option<String>,
}

impl Dialogs {
    pub fn open(&self) -> bool {
        self.settings || self.rename.is_some() || self.closing.is_some() || !self.recover.is_empty() || self.export.is_some() || self.details.is_some() || self.leaving || self.offer.is_some()
    }
    pub fn start_export(&mut self, s: &Shown) {
        if self.export.is_none() {
            let r = s.p.recipes.first().cloned().unwrap_or(Recipe { quality: 0.8, part: if s.p.loop_range.is_some() { Stretch::Loop } else { Stretch::Whole }, ..Default::default() });
            self.export = Some(Exporting { r, keep: None, go: false, progress: Default::default(), stop: Default::default(), running: false, result: None });
        }
    }
    #[cfg(test)]
    pub fn press_export(&mut self) {
        self.export.iter_mut().for_each(|x| x.go = true);
    }
    pub fn start_details(&mut self, s: &Shown) {
        self.details = Some((s.p.name.clone(), s.p.author.clone(), s.p.notes.clone(), s.p.beats_per_bar));
    }
}

pub fn modal(ui: &Ui, id: &str, width: f32, content: impl FnOnce(&mut Ui)) -> bool {
    let t = th();
    let frame = Frame::new().fill(t.raised).stroke(Stroke::new(1.0, t.line)).corner_radius(12).inner_margin(22).shadow(eframe::egui::epaint::Shadow { offset: [0, 14], blur: 44, spread: 0, color: Color32::from_black_alpha(170) });
    Modal::new(eframe::egui::Id::unique(id)).frame(frame).backdrop_color(Color32::from_black_alpha(120)).show(ui.ctx(), |ui| {
        ui.set_width(width);
        content(ui)
    }).should_close()
}

pub fn accent(ui: &mut Ui, text: &str) -> bool {
    let t = th();
    ui.add(Button::new(RichText::new(text).color(t.on_accent).family(bold())).fill(t.accent).min_size(vec2(96.0, 32.0))).clicked()
}
pub fn plain(ui: &mut Ui, text: &str) -> bool {
    ui.add(Button::new(text).min_size(vec2(84.0, 32.0))).clicked()
}
/// Buttons at the right end, the main one last.
pub fn row(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    ui.add_space(12.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Layout::right_to_left(Align::Center), content);
}

pub fn show(app: &mut App, ui: &mut Ui, s: Option<&Shown>) {
    leaving(app, ui);
    closing(app, ui);
    recover(app, ui);
    settings(app, ui);
    offer(app, ui);
    if !app.dialogs.settings { crate::panels::arrivals(app, ui) }
    let Some(s) = s else { return };
    crate::sections::window(app, ui.ctx(), s);
    crate::scripts::window(app, ui.ctx(), s);
    crate::browser::keeping(app, ui.ctx());
    crate::origins::window(app, ui.ctx(), s);
    crate::beside::window(app, ui.ctx(), s);
    crate::ear::window(app, ui.ctx(), s);
    crate::weigh::windows(app, ui.ctx(), s);
    rename(app, ui, s);
    details(app, ui, s);
    export(app, ui, s);
}

/// The groups of the settings, each with its name and what it is about.
pub const EXTENSIONS: usize = 9;
pub const MODELS: usize = 7;
pub const INSTRUMENTS: usize = 5;
pub const ASSISTANTS: usize = 6;
const GROUPS: [(&str, &str); 10] = [
    ("Sound", "Where you hear Kanade, and what it records from"),
    ("Performance", "How much of the computer Kanade may use"),
    ("Kept sounds", "Tracks that nobody changes can be played from the disk instead of being calculated again and again. You hear no difference"),
    ("Look", "Colours and movement"),
    ("Folders", "Where Kanade finds sounds and plugins"),
    ("Sound sources", "Instruments and recordings that do not come with Kanade: free ones to download, and those of FL Studio if you have it"),
    ("Assistants", "Let an AI assistant work in Kanade with you"),
    ("Models", "Trained networks that others have made, as extra tools. They run on this computer only"),
    ("Keys", "The most useful keys and mouse moves"),
    ("Extensions", "Small programs that add to Kanade. Each can only do what you allow it"),
];

fn settings(app: &mut App, ui: &Ui) {
    if !app.dialogs.settings { return }
    // Asking for the devices takes a moment, so it is done once.
    let (outs, ins) = app.dialogs.devices.get_or_insert_with(|| (kanade_engine::devices::outputs(), kanade_engine::devices::inputs())).clone();
    let mut x = app.settings.clone();
    let mut done = false;
    let theme = x.theme;
    let t = th();
    done |= modal(ui, "settings", 720.0, |ui| {
        ui.heading("Settings");
        ui.add_space(10.0);
        let (list, page) = (150.0, vec2(720.0 - 150.0 - 22.0, 430.0));
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 22.0;
            ui.allocate_ui_with_layout(vec2(list, page.y), Layout::top_down(Align::LEFT), |ui| ScrollArea::vertical().id_salt("settings groups").auto_shrink(false).show(ui, |ui| {
                ui.set_width(list);
                ui.spacing_mut().item_spacing.y = 4.0;
                for (i, (name, _)) in GROUPS.iter().enumerate() {
                    let (r, b) = ui.allocate_exact_size(vec2(list, 32.0), Sense::click());
                    let here = app.dialogs.group == i && (i != EXTENSIONS || app.dialogs.extension.is_none());
                    if here || b.hovered() { flat(ui.painter(), r, 7.0, if here { mix(t.accent, t.raised, 0.78) } else { lift(t.raised, 8) }) }
                    label(ui.painter(), *name, r.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, 13.5, here, if here { t.text } else { t.dim }, list - 20.0);
                    if b.clicked() { (app.dialogs.group, app.dialogs.extension) = (i, None) }
                }
                for e in crate::panels::with_pages() {
                    let (r, b) = ui.allocate_exact_size(vec2(list, 28.0), Sense::click());
                    let r = r.with_min_x(r.min.x + 14.0);
                    let here = app.dialogs.group == EXTENSIONS && app.dialogs.extension.as_ref() == Some(&e.about.name);
                    if here || b.hovered() { flat(ui.painter(), r, 7.0, if here { mix(t.accent, t.raised, 0.78) } else { lift(t.raised, 8) }) }
                    label(ui.painter(), e.about.title(), r.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, 12.5, here, if here { t.text } else { t.dim }, list - 34.0);
                    if b.clicked() { (app.dialogs.group, app.dialogs.extension) = (EXTENSIONS, Some(e.about.name.clone())) }
                }
            }));
            ui.allocate_ui_with_layout(page, Layout::top_down(Align::LEFT), |ui| {
                ui.set_min_size(page);
                let group = app.dialogs.group.min(GROUPS.len() - 1);
                let own = app.dialogs.extension.clone().filter(|_| group == EXTENSIONS);
                let about = own.as_ref().and_then(|n| kanade_core::extension::find(n)).map_or(GROUPS[group].1.to_owned(), |e| e.about.about.clone());
                ui.add(Label::new(RichText::new(about).color(t.dim)).wrap());
                ui.add_space(10.0);
                ScrollArea::vertical().id_salt(("settings page", group, &own)).auto_shrink(false).show(ui, |ui| match group {
                    0 => sound_page(ui, &mut x, &outs, &ins),
                    1 => performance_page(ui, &mut x),
                    2 => kept_page(app, ui, &mut x),
                    3 => {
                        for (i, t) in THEMES.iter().enumerate() { ui.radio_value(&mut x.theme, i, t.name); }
                        ui.add_space(10.0);
                        ui.checkbox(&mut x.follow, "Scroll along with the song while it plays");
                    }
                    4 => folders_page(app, ui, &mut x),
                    INSTRUMENTS => sources_page(app, ui, &mut x),
                    ASSISTANTS => assistants_page(app, ui),
                    MODELS => models_page(app, ui, &mut x),
                    8 => keys_page(ui),
                    _ => match &own { Some(n) => crate::panels::page(app, ui, n), None => crate::panels::overview(app, ui, &mut x.no_installs) },
                });
            });
        });
        row(ui, |ui| done |= accent(ui, "Done"));
    });
    if x != app.settings {
        if x.theme != theme { apply(ui.ctx(), THEMES[x.theme]) }
        if x.plugin_folders != app.settings.plugin_folders || x.fl_instruments != app.settings.fl_instruments { app.browser.look_again() }
        app.settings = x;
        app.save_settings();
    }
    if app.dialogs.group != MODELS { app.dialogs.models = None }
    if done { (app.dialogs.settings, app.dialogs.devices, app.dialogs.models) = (false, None, None) }
}

type Prefs = kanade_studio::settings::Settings;

/// A setting with its name above and a line of explanation below.
fn setting(ui: &mut Ui, name: &str, about: &str, content: impl FnOnce(&mut Ui)) {
    ui.label(RichText::new(name).family(bold()));
    content(ui);
    if !about.is_empty() { ui.add(Label::new(RichText::new(about).color(th().faint).size(12.0)).wrap()); }
    ui.add_space(12.0);
}

fn sound_page(ui: &mut Ui, x: &mut Prefs, outs: &[String], ins: &[String]) {
    let device = |ui: &mut Ui, id: &str, now: &mut Option<String>, list: &[String]| {
        ComboBox::from_id_salt(id).width(400.0).truncate().selected_text(now.as_deref().unwrap_or("The one Windows uses")).show_ui(ui, |ui| {
            ui.selectable_value(now, None, "The one Windows uses");
            for d in list { ui.selectable_value(now, Some(d.clone()), d); }
        });
    };
    setting(ui, "Play sound on", "", |ui| device(ui, "output", &mut x.output, outs));
    setting(ui, "Record from", "Your microphone, or an instrument plugged into the computer", |ui| device(ui, "input", &mut x.input, ins));
}

fn performance_page(ui: &mut Ui, x: &mut Prefs) {
    let all = kanade_studio::cores::all();
    setting(ui, "Processor cores for exports", "Shared by everything heavy: exports, separate track files and the listening checks of assistants. When all are busy, the next export waits its turn. More cores make exports faster, most of all of songs with many tracks.", |ui| {
        ui.horizontal(|ui| {
            let mut own = x.cores.is_some();
            let mut n = x.cores();
            let slide = ui.add_enabled(own, Slider::new(&mut n, 1..=all).text(format!("of {all}")));
            if ui.checkbox(&mut own, "Choose myself").changed() || slide.changed() { x.cores = own.then_some(n) }
        });
    });
    setting(ui, "Processor cores for listening", "Tracks are played side by side on so many cores, so that large songs play without stutter. The sound is the same with any number. Small songs only use one.", |ui| {
        ui.horizontal(|ui| {
            let mut own = x.live_cores.is_some();
            let mut n = x.live_cores();
            let slide = ui.add_enabled(own, Slider::new(&mut n, 1..=all).text(format!("of {all}")));
            if ui.checkbox(&mut own, "Choose myself").changed() || slide.changed() { x.live_cores = own.then_some(n) }
        });
    });
    setting(ui, "Samples per second while listening", "How finely sound is calculated. 48,000 holds everything people can hear, and Windows fits it to your sound card. 96,000 needs about twice the processor time. Exports have their own choice.", |ui| {
        let name = |r: u32| match r { 0 => "The same as the sound card".into(), 48000 => "48,000 (recommended)".into(), r => format!("{},{:03}", r / 1000, r % 1000) };
        ComboBox::from_id_salt("rate").width(300.0).selected_text(name(x.rate)).show_ui(ui, |ui| for r in kanade_studio::settings::RATES { ui.selectable_value(&mut x.rate, r, name(r)); });
    });
    let whole = kanade_studio::cores::memory().round() as u32;
    setting(ui, "Memory", &format!("When Kanade and its plugins use more than this, heavy work waits for its turn instead of running side by side. In use now: {:.1} GB.", kanade_studio::cores::memory_used()), |ui| {
        ui.horizontal(|ui| {
            let mut own = x.memory.is_some();
            let mut n = x.memory_gb();
            let slide = ui.add_enabled(own, Slider::new(&mut n, 1..=whole.max(2)).suffix(" GB"));
            if ui.checkbox(&mut own, "Choose myself").changed() || slide.changed() { x.memory = own.then_some(n) }
        });
    });
    const SPEEDS: [(Option<u32>, &str); 4] = [(None, "Chosen by Windows"), (Some(256), "Quick (needs a fast computer)"), (Some(1024), "Balanced"), (Some(4096), "Safe (if the sound crackles)")];
    setting(ui, "Response", "How soon a key sounds after you press it. If the sound crackles while a song plays, choose a safer one.", |ui| {
        let now = SPEEDS.iter().find(|b| b.0 == x.block).map_or_else(|| format!("{} samples", x.block.unwrap_or(0)), |b| b.1.into());
        ComboBox::from_id_salt("block").width(300.0).selected_text(now).show_ui(ui, |ui| for (n, name) in SPEEDS { ui.selectable_value(&mut x.block, n, name); });
    });
}

fn kept_page(app: &mut App, ui: &mut Ui, x: &mut Prefs) {
    use kanade_studio::settings::When;
    setting(ui, "Keep unchanged tracks", "When you change a track, you hear that at once. A moment later its sound is kept anew, and only the part around the change is calculated again.", |ui| {
        ui.radio_value(&mut x.cache, When::Large, "When a song needs much of the computer (recommended)");
        ui.radio_value(&mut x.cache, When::Always, "Always");
        ui.radio_value(&mut x.cache, When::Never, "Never, only tracks that I freeze");
    });
    setting(ui, "Plugins", "Saves the most, but Kanade has to open each plugin a second time in the background, which needs time and memory.", |ui| {
        ui.add_enabled_ui(x.cache != When::Never, |ui| ui.checkbox(&mut x.cache_plugins, "Also tracks with plugins"));
    });
    let place = app.studio.kept.folder();
    let mut moved = None;
    setting(ui, "Folder", "Choose a quick disk with room, not a slow external one. What was kept so far is deleted when you change it, and calculated again.", |ui| {
        ui.add(Label::new(place.display().to_string()).truncate().selectable(true));
        ui.horizontal(|ui| {
            if ui.button("Choose...").clicked() { moved = Some(true) }
            if x.cache_folder.is_some() && ui.button("Use Kanade's own").clicked() { moved = Some(false) }
        });
    });
    match moved {
        Some(true) => app.work("Choosing", || crate::files::FileDialog::new().pick_folder().ok_or(kanade_core::Error(String::new())), |app, f| {
            if app.settings.cache_folder.as_ref() == Some(&f) { return }
            app.studio.kept.clear();
            app.settings.cache_folder = Some(f);
            app.save_settings();
        }),
        Some(false) => { app.studio.kept.clear(); x.cache_folder = None }
        None => {}
    }
    // Looking at the folder takes a moment, so it is done once in a while.
    let (id, now) = (eframe::egui::Id::unique("kept size"), ui.input(|i| i.time));
    let known = ui.data(|d| d.get_temp::<(f64, u64)>(id)).filter(|k| now - k.0 < 1.0);
    let size = known.map_or_else(|| { let n = app.studio.kept.size(); ui.data_mut(|d| d.insert_temp(id, (now, n))); n }, |k| k.1);
    setting(ui, "Space", "A track that sounds for four minutes needs about 90 MB; silence needs none. The oldest sounds go first when there is no room.", |ui| {
        let mut n = x.kept_gb();
        if ui.add(Slider::new(&mut n, 1..=500).logarithmic(true).suffix(" GB")).changed() { x.kept = Some(n) }
        ui.horizontal(|ui| {
            ui.label(format!("{:.1} GB in use", size as f64 / 1e9));
            if ui.add_enabled(size > 0, Button::new("Delete all")).on_hover_text("Nothing is lost: what is needed is calculated again").clicked() { app.studio.kept.clear(); ui.data_mut(|d| d.remove::<(f64, u64)>(id)); }
        });
    });
}

fn folders_page(app: &mut App, ui: &mut Ui, x: &mut Prefs) {
    for (title, about, plugins) in [("Sounds", "Shown in the browser", false), ("More plugins", "Besides the usual folder, where installers put them", true)] {
        setting(ui, title, about, |ui| {
            let list = if plugins { &mut x.plugin_folders } else { &mut x.folders };
            let mut out = None;
            for (i, f) in list.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.small_button("Remove").on_hover_text("Only from this list. The files stay").clicked() { out = Some(i) }
                    ui.add(Label::new(f.display().to_string()).truncate());
                });
            }
            if let Some(i) = out { list.remove(i); }
            if ui.button("Add a folder...").clicked() {
                app.work("Choosing", || crate::files::FileDialog::new().pick_folder().ok_or(kanade_core::Error(String::new())), move |app, f| {
                    let list = if plugins { &mut app.settings.plugin_folders } else { &mut app.settings.folders };
                    if !list.contains(&f) { list.push(f) }
                    if plugins { app.browser.look_again() }
                    app.save_settings();
                });
            }
        });
    }
    setting(ui, "Your recordings", "Everything you record is kept here", |ui| { ui.add(Label::new(app.studio.recordings.display().to_string()).truncate().selectable(true)); });
}

fn assistants_page(app: &mut App, ui: &mut Ui) {
    use kanade_studio::connect::{Assistant, State};
    // Their settings are files, which are read again once in a while.
    let (id, now) = (eframe::egui::Id::unique("assistants"), ui.input(|i| i.time));
    let known = ui.data(|d| d.get_temp::<(f64, Vec<Result<State, String>>)>(id)).filter(|k| now - k.0 < 3.0);
    let states = known.map_or_else(|| {
        let l: Vec<_> = Assistant::ALL.iter().map(|a| a.state().map_err(|e| e.0)).collect();
        ui.data_mut(|d| d.insert_temp(id, (now, l.clone())));
        l
    }, |k| k.1);
    let line = |app: &mut App, ui: &mut Ui, text: String| {
        ui.horizontal(|ui| {
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(text.clone());
                app.toast("Copied", false);
            }
            ui.add(Label::new(RichText::new(&text).monospace().size(12.0)).truncate()).on_hover_text(&text);
        });
    };
    let t = th();
    ui.add(Label::new("A connected assistant sees the same songs as this window, and every change it makes to them can be undone.").wrap());
    ui.add_space(10.0);
    for (a, state) in Assistant::ALL.into_iter().zip(states) {
        setting(ui, a.name(), if matches!(state, Ok(State::Missing)) { "" } else { a.then() }, |ui| {
            ui.horizontal(|ui| {
                let (word, off) = match &state { Ok(State::Free) => (Some("Connect"), false), Ok(State::Other(_)) => (Some("Connect to this one"), true), Ok(State::Off) => (Some("Switch on"), true), Ok(State::Connected) => (None, true), _ => (None, false) };
                if let Some(w) = word && ui.button(w).on_hover_text(format!("Adds Kanade to the settings of {}. Nothing else in them changes", a.name())).clicked() { change(app, a, true, id) }
                if off && ui.button("Disconnect").on_hover_text(format!("Takes Kanade out of the settings of {}", a.name())).clicked() { change(app, a, false, id) }
                let (text, c) = match &state { Ok(s) => (s.text(), if *s == State::Connected { GOOD } else { t.dim }), Err(e) => (e.clone(), t.dim) };
                let mut text = text.chars();
                let text: String = text.next().into_iter().flat_map(char::to_uppercase).chain(text).collect();
                ui.add(Label::new(RichText::new(&text).color(c)).truncate()).on_hover_text(&text);
            });
            line(app, ui, a.line());
        });
    }
    setting(ui, "Other assistants", "For any program that speaks MCP: the command that connects it, and its argument", |ui| line(app, ui, format!("\"{}\" mcp", std::env::current_exe().unwrap_or_default().display())));
}

fn change(app: &mut App, a: kanade_studio::connect::Assistant, on: bool, seen: eframe::egui::Id) {
    app.work(&format!("{} {}", if on { "Connecting" } else { "Disconnecting" }, a.name()), move || if on { a.connect() } else { a.disconnect() }, move |app, _| {
        app.ctx.data_mut(|d| d.remove::<(f64, Vec<Result<kanade_studio::connect::State, String>>)>(seen));
        app.toast(if on { format!("{} is connected. {}", a.name(), a.then()) } else { format!("{} no longer uses Kanade", a.name()) }, false)
    });
}

fn sources_page(app: &mut App, ui: &mut Ui, x: &mut Prefs) {
    let busy = app.studio.is_fetching();
    for s in kanade_studio::sources::all() {
        let (here, all) = (s.here(), s.instruments.len());
        setting(ui, &s.title, &format!("By {}, licence {}. {}", s.maker, s.licence, if s.complete() { format!("All {all} instruments are on this computer") } else { format!("A download of {}. Only the {all} finished instruments are kept, which need {}", s.large(), s.small()) }), |ui| {
            ui.add(Label::new(&s.about).wrap());
            ui.horizontal(|ui| {
                if !s.complete() {
                    let text = if busy { "Fetching..." } else if here > 0 { "Download the rest" } else { "Download" };
                    if ui.add_enabled(!busy, Button::new(text)).on_hover_text("From its makers' page on GitHub").clicked() { get(app, &s.name, false) }
                    if ui.add_enabled(!busy, Button::new("I have the zip...")).on_hover_text("Choose the archive if you have downloaded it yourself. Nothing is fetched then").clicked() { get(app, &s.name, true) }
                }
                if here > 0 && ui.add_enabled(!busy, Button::new("Remove")).on_hover_text("Deletes its instruments from this computer. Songs that use them are silent there until you download them again").clicked() && let Err(e) = app.studio.drop_source(&s.name) { app.toast(e.0, true) }
                ui.hyperlink_to("About it", &s.link);
            });
        });
    }
    let fl = app.dialogs.fl_studio.get_or_insert_with(kanade_plugins::fl::program).clone();
    let about = match &fl { Some(p) => format!("By Image-Line. Found in {}. Nothing is copied, and its terms apply to what you use", p.display()), None => "By Image-Line. It is not installed on this computer".into() };
    setting(ui, "FL Studio", &about, |ui| ui.add_enabled_ui(fl.is_some(), |ui| {
        ui.checkbox(&mut x.fl_instruments, "Its instruments, such as Sytrus and FLEX").on_hover_text("In the browser, in the group FL Studio. They need FL Studio's own VST plugin");
        ui.checkbox(&mut x.fl_samples, "Its recordings: drums, voices, noises").on_hover_text("In the browser under Your sounds");
    }).inner);
    setting(ui, "Downloaded instruments lie in", "", |ui| { ui.add(Label::new(app.studio.instruments.display().to_string()).truncate().selectable(true)); });
}

/// Has a collection fetched, or made from an archive the user chooses.
fn get(app: &mut App, name: &str, own: bool) {
    let (studio, name) = (app.studio.clone(), name.to_owned());
    let title = kanade_studio::sources::named(&name).map_or(String::new(), |s| s.title.clone());
    app.work(&format!("{} {title}", if own { "Reading" } else { "Downloading" }), move || {
        let file = if own { Some(crate::files::FileDialog::new().add_filter("Archive", &["zip"]).pick_file().ok_or(kanade_core::Error(String::new()))?) } else { None };
        studio.fetch_source(&name, file.as_deref(), &kanade_core::Author::User)
    }, |app, l| app.toast(format!("{} real instruments are ready to play", l.len()), false));
}

/// Asks whether a collection may be fetched: at the first start, when a sound needs it, or when an assistant would like it.
fn offer(app: &mut App, ui: &Ui) {
    let wish = app.studio.wished.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(n) = wish { app.dialogs.offer = Some((n, "An assistant would like to use them.".into())) }
    // One question at a time.
    if app.dialogs.settings || !app.dialogs.recover.is_empty() { return }
    let Some((name, why)) = app.dialogs.offer.clone() else { return };
    let Some(s) = kanade_studio::sources::named(&name).ok().filter(|s| !s.complete() && !app.studio.is_fetching()) else { app.dialogs.offer = None; return };
    let t = th();
    let mut answer = None;
    let closed = modal(ui, "offer", 470.0, |ui| {
        ui.heading("Download free real instruments?");
        ui.add_space(8.0);
        if !why.is_empty() { ui.add(Label::new(why).wrap()); ui.add_space(4.0); }
        ui.add(Label::new(format!("{}.", s.about)).wrap());
        ui.add_space(6.0);
        ui.add(Label::new(RichText::new(format!("They were recorded note by note by {} for \"{}\" and may be used for everything ({}). Kanade downloads {} from GitHub, makes {} instruments of it and keeps only those, {}. You can go on working meanwhile.", s.maker, s.title, s.licence, s.large(), s.instruments.len(), s.small())).color(t.dim)).wrap());
        ui.hyperlink_to("About it", &s.link);
        row(ui, |ui| {
            if accent(ui, "Download") { answer = Some(Some(false)) }
            if plain(ui, "Not now") { answer = Some(None) }
            if plain(ui, "I have the zip...") { answer = Some(Some(true)) }
        });
    });
    if answer.is_none() && !closed { return }
    app.dialogs.offer = None;
    if !app.settings.offered { app.settings.offered = true; app.save_settings() }
    match answer { Some(Some(own)) => get(app, &name, own), _ => app.toast("You find them later under Settings > Sound sources", false) }
}

fn models_page(app: &mut App, ui: &mut Ui, x: &mut Prefs) {
    let list = app.dialogs.models.get_or_insert_with(|| app.studio.models()).clone();
    for m in list {
        let size = m.files.iter().map(|f| f.size).sum::<u64>() as f64 / 1e6;
        setting(ui, &m.name, &format!("{size:.1} MB, by {}, licence {}", if m.author.is_empty() { "?" } else { &m.author }, m.licence), |ui| {
            ui.add(Label::new(&m.about).wrap());
            ui.horizontal(|ui| {
                let busy = app.dialogs.fetching.contains(&m.name);
                if m.installed {
                    if ui.button("Remove").on_hover_text("Deletes its files from this computer").clicked() {
                        if let Err(e) = app.studio.remove_model(&m.name) { app.toast(e.0, true) }
                        app.dialogs.models = None;
                    }
                } else if ui.add_enabled(!busy, Button::new(if busy { "Fetching..." } else { "Install" })).on_hover_text("Fetches it from its makers").clicked() { fetch(app, m.clone(), |_| ()) }
                if m.home.starts_with("https://") { ui.hyperlink_to("About it", &m.home); }
            });
        });
    }
    let mut may = !x.no_installs;
    setting(ui, "Assistants", "Models are data and cannot start programs. Every one that an assistant installs is listed here.", |ui| if ui.checkbox(&mut may, "Assistants may install models and extensions, and allow extensions things").changed() { x.no_installs = !may });
}

/// Installs a model, and then does something with it.
pub fn fetch(app: &mut App, m: kanade_studio::models::Model, then: impl FnOnce(&mut App) + Send + 'static) {
    let (studio, name) = (app.studio.clone(), m.name.clone());
    app.dialogs.fetching.push(name.clone());
    app.work(&format!("Fetching {name}"), move || Ok(studio.install_model(m, &kanade_core::Author::User).map(|_| ())), move |app, done| {
        app.dialogs.fetching.retain(|n| *n != name);
        app.dialogs.models = None;
        match done {
            Ok(()) => then(app),
            Err(e) => app.toast(e.0, true),
        }
    });
}

fn keys_page(ui: &mut Ui) {
    const KEYS: [(&str, &[(&str, &str)]); 4] = [
        ("Everywhere", &[("Space", "Play or stop"), ("Ctrl+Z, Ctrl+Y", "Undo, redo"), ("Ctrl+S", "Save"), ("F5, F6, F7, F8", "Piano roll, mixer, sound, layers"), ("F9", "Check the song")]),
        ("On the song", &[("Double-click", "Add a part, or open one"), ("C", "Cut the clip under the mouse"), ("Drag an edge", "Shorten or lengthen a clip"), ("Shift+drag", "Choose a stretch, to comment on it or cut it out"), ("M", "Mute the chosen clips"), ("Delete", "Remove them"), ("Alt+wheel", "Taller or flatter tracks")]),
        ("In the piano roll", &[("Click", "Add a note"), ("Right-click", "Remove a note"), ("Ctrl+drag", "Choose notes"), ("Arrow up, down", "Move them by one key, with Shift by an octave")]),
        ("On knobs and sliders", &[("Drag up or down", "Change it, with Shift more finely"), ("Double-click", "Back to where it started"), ("Right-click", "Type a value")]),
    ];
    for (name, keys) in KEYS {
        ui.label(RichText::new(name).family(bold()));
        Grid::new(name).num_columns(2).min_col_width(130.0).spacing(vec2(16.0, 5.0)).show(ui, |ui| for (k, what) in keys {
            ui.label(RichText::new(*k).color(th().accent));
            ui.label(*what);
            ui.end_row();
        });
        ui.add_space(12.0);
    }
}

fn rename(app: &mut App, ui: &Ui, s: &Shown) {
    let Some(mut r) = app.dialogs.rename.take() else { return };
    let s = &match &r { Rename::Track(i, _) | Rename::Pattern(i, _) => app.on(s, *i), _ => s.clone() };
    let keeps = matches!(r, Rename::Theme(..) | Rename::Sound(..) | Rename::Keep(..));
    let (title, text) = match &mut r {
        Rename::Track(_, x) => ("Track", x),
        Rename::Layer(_, x) => ("Layer", x),
        Rename::Scene(_, x) => ("Scene", x),
        Rename::Run(_, x) => ("Run of scenes", x),
        Rename::Pattern(_, x) => ("Pattern", x),
        Rename::Marker(_, x) => ("Section", x),
        Rename::Order(_, x) => ("Order", x),
        Rename::Collection(_, x) => ("Collection", x),
        Rename::Theme(_, _, x) => ("Theme", x),
        Rename::Sound(_, _, x) => ("Sound", x),
        Rename::Keep(x) | Rename::Version(_, x) => ("Version", x),
        Rename::Alternative(_, _, x) => ("Alternative", x),
    };
    let (mut ok, mut no) = (false, false);
    no |= modal(ui, "rename", 320.0, |ui| {
        ui.heading(format!("{title} name"));
        ui.add_space(8.0);
        let first = ui.ctx().data_mut(|d| { let k = eframe::egui::Id::unique("rename fresh"); let f = d.get_temp::<bool>(k).unwrap_or(true); d.insert_temp(k, false); f });
        let mut e = TextEdit::singleline(text).desired_width(f32::INFINITY).margin(vec2(8.0, 7.0)).show(ui);
        if first {
            e.response.request_focus();
            // The old name is chosen, so typing replaces it.
            e.state.cursor.set_char_range(Some(text::CCursorRange::two(text::CCursor::new(0), text::CCursor::new(text.chars().count()))));
            e.state.store(ui.ctx(), e.response.id);
        }
        ok = e.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        row(ui, |ui| {
            ok |= accent(ui, if keeps { "Keep" } else { "Rename" });
            no |= plain(ui, "Cancel");
        });
    });
    if ok || no { ui.ctx().data_mut(|d| d.remove::<bool>(eframe::egui::Id::unique("rename fresh"))) }
    if ok {
        let done = match &mut r {
            Rename::Collection(c, x) => { c.head.name = std::mem::take(x); c.save() }
            Rename::Theme(c, i, x) => app.studio.keep_theme(&kanade_core::Author::User, c, s.id, *i, x.trim(), ""),
            Rename::Sound(c, i, x) => app.studio.keep_sound(c, s.id, *i, x.trim(), ""),
            Rename::Keep(x) => app.studio.current(s.id).and_then(|_| app.studio.edit(s.id, &kanade_core::Author::User, "Keep a version", |p| Ok(p.keep_version(x.trim())))).map(|_| ()),
            _ => { app.edit(s, "Rename", |p| {
                match &r {
                    Rename::Layer(i, x) => p.layer_mut(*i)?.name = x.clone(),
                    Rename::Scene(i, x) => p.scene_mut(*i)?.name = x.clone(),
                    Rename::Run(i, x) => p.run_mut(*i)?.name = x.clone(),
                    Rename::Track(i, x) => p.track_mut(*i)?.name = x.clone(),
                    Rename::Pattern(i, x) => p.pattern_mut(*i)?.name = x.clone(),
                    Rename::Marker(at, x) => p.rename_marker(*at, x),
                    Rename::Order(i, x) => p.order_mut(*i)?.name = x.clone(),
                    Rename::Version(i, x) => if let Some(v) = p.versions.iter_mut().find(|v| v.id == *i) { std::sync::Arc::make_mut(v).name = x.clone() },
                    Rename::Alternative(c, i, x) => if let Some(o) = p.choice_mut(*c)?.options.get_mut(*i) { o.name = x.clone() },
                    _ => {}
                }
                Ok(())
            }); return }
        };
        app.done_with(done);
    } else if !no {
        app.dialogs.rename = Some(r);
    }
}

fn details(app: &mut App, ui: &Ui, s: &Shown) {
    let Some((mut name, mut author, mut notes, mut beats)) = app.dialogs.details.take() else { return };
    let (mut ok, mut no) = (false, false);
    no |= modal(ui, "details", 420.0, |ui| {
        ui.heading("Song details");
        ui.add_space(8.0);
        Grid::new("details").num_columns(2).spacing(vec2(14.0, 10.0)).show(ui, |ui| {
            ui.label("Name"); ui.add(TextEdit::singleline(&mut name).desired_width(300.0)); ui.end_row();
            ui.label("Author"); ui.add(TextEdit::singleline(&mut author).desired_width(300.0)); ui.end_row();
            ui.label("Beats per bar"); ui.add(DragValue::new(&mut beats).range(1..=32)); ui.end_row();
            ui.label("Notes"); ui.add(TextEdit::multiline(&mut notes).desired_width(300.0).desired_rows(5)); ui.end_row();
        });
        row(ui, |ui| { ok = accent(ui, "Apply"); no |= plain(ui, "Cancel"); });
    });
    if ok {
        app.edit(s, "Change the song's details", |p| { (p.name, p.author, p.notes, p.beats_per_bar) = (name, author, notes, beats); Ok(()) });
    } else if !no {
        app.dialogs.details = Some((name, author, notes, beats));
    }
}

const KINDS: [(&str, &str, &str); 5] = [("WAV", "wav", "Exact, large. For editing and game engines"), ("FLAC", "flac", "Exact, about half the size"), ("OGG", "ogg", "Small, repeats without a gap. For games"), ("MP3", "mp3", "Small, plays everywhere"), ("M4A", "m4a", "Small, for phones and the web")];

fn export(app: &mut App, ui: &Ui, s: &Shown) {
    let Some(mut x) = app.dialogs.export.take() else { return };
    let (mut go, mut no) = (std::mem::take(&mut x.go), false);
    let t = th();
    let kind = |r: &Recipe| KINDS.iter().position(|k| k.1 == r.ending).unwrap_or(0);
    let outside = modal(ui, "export", 500.0, |ui| {
        ui.horizontal(|ui| {
            ui.heading(format!("Export \"{}\"", s.p.name));
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::right_to_left(Align::Center), |ui| if !s.p.recipes.is_empty() {
                let kept = s.p.recipes.iter().any(|r| r.name == x.r.name);
                ComboBox::from_id_salt("recipe").selected_text(if kept { x.r.name.as_str() } else { "Recipes" }).show_ui(ui, |ui| for r in &s.p.recipes {
                    if ui.selectable_label(x.r.name == r.name, &r.name).clicked() { x.r = r.clone() }
                }).response.on_hover_text("Choices you kept for this song");
            });
        });
        ui.add_space(8.0);
        ui.add_enabled_ui(!x.running, |ui| {
            let r = &mut x.r;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for k in &KINDS { if ui.add_sized([94.0, 32.0], Button::selectable(r.ending == k.1, k.0)).clicked() { r.ending = k.1.into() } }
            });
            let k = kind(r);
            ui.label(RichText::new(KINDS[k].2).color(t.dim).size(12.5));
            ui.add_space(6.0);
            Grid::new("export").num_columns(2).spacing(vec2(16.0, 10.0)).show(ui, |ui| {
                ui.label("Write");
                ui.vertical(|ui| {
                    ui.checkbox(&mut r.mix, "The whole song");
                    ui.add_enabled(!s.p.layers.is_empty(), Checkbox::new(&mut r.layers, "Each layer as its own file")).on_hover_text("With its share of shared echoes. All files start together and are equally long, so that they fit exactly").on_disabled_hover_text("Group tracks into layers first, in the Layers panel");
                    if r.layers { ui.indent("master", |ui| ui.checkbox(&mut r.master, "Through the effects of Master").on_hover_text("Without them, the layers add up exactly to the song before those effects")); }
                    ui.checkbox(&mut r.tracks, "Each track as its own file");
                    ui.checkbox(&mut r.describe, "A description for programs").on_hover_text("A .json file with tempo, key, exact lengths, sections, files and loudness");
                });
                if s.p.layers.is_empty() { r.layers = false }
                ui.end_row();
                if r.describe {
                    ui.label("Tags").on_hover_text("Free words for the description, with commas between them");
                    let mut text = r.tags.join(", ");
                    if ui.add(TextEdit::singleline(&mut text).hint_text("calm, night").desired_width(260.0)).changed() { r.tags = text.split(',').map(|w| w.trim_start().to_owned()).collect() }
                    ui.end_row();
                }
                if !s.p.scenes.is_empty() || !s.p.markers.is_empty() {
                    ui.label("Play");
                    let now = match (&r.order, &r.run, &r.scene) { _ if r.sections => "Every section on its own".into(), (Some(n), ..) => format!("The order {n}"), (_, Some(n), _) => format!("The run {n}"), (_, _, Some(n)) => format!("The scene {n}"), _ => "The song as it is".into() };
                    ComboBox::from_id_salt("scene").width(260.0).selected_text(now).show_ui(ui, |ui| {
                        let mut pick = |ui: &mut Ui, text: String, hint: &str, new: (Option<&String>, Option<&String>, Option<&String>, bool)| {
                            let on = (r.order.as_ref(), r.run.as_ref(), r.scene.as_ref(), r.sections) == new;
                            let x = ui.selectable_label(on, text);
                            if (if hint.is_empty() { x } else { x.on_hover_text(hint) }).clicked() { (r.order, r.run, r.scene, r.sections) = (new.0.cloned(), new.1.cloned(), new.2.cloned(), new.3) }
                        };
                        pick(ui, "The song as it is".into(), "", (None, None, None, false));
                        if !s.p.markers.is_empty() { pick(ui, "Every section on its own".into(), "A file for each, named after it", (None, None, None, true)) }
                        for x in &s.p.orders { pick(ui, format!("The order {}", x.name), "The sections one after another in this order", (Some(&x.name), None, None, false)) }
                        for x in &s.p.scenes { pick(ui, format!("The scene {}", x.name), "", (None, None, Some(&x.name), false)) }
                        for x in &s.p.runs { pick(ui, format!("The run {}", x.name), "Scenes one after another, as one piece", (None, Some(&x.name), None, false)) }
                    });
                    ui.end_row();
                }
                if !s.p.choices.is_empty() {
                    ui.label("Alternatives");
                    ComboBox::from_id_salt("each").width(260.0).selected_text(r.each.as_ref().map_or("The chosen ones".into(), |n| format!("Each one of {n}"))).show_ui(ui, |ui| {
                        ui.selectable_value(&mut r.each, None, "The chosen ones");
                        for c in &s.p.choices { ui.selectable_value(&mut r.each, Some(c.name.clone()), format!("Each one of {}", c.name)).on_hover_text("A file for each, named after it"); }
                    });
                    ui.end_row();
                }
                if r.describe {
                    ui.label("Its form");
                    let own: Vec<String> = app.studio.scripts().into_iter().filter(|x| !x.built_in).map(|x| x.name).collect();
                    ComboBox::from_id_salt("shape").width(260.0).selected_text(r.shape.as_ref().map_or("Kanade's own".into(), |n| format!("Made by the script {n}"))).show_ui(ui, |ui| {
                        ui.selectable_value(&mut r.shape, None, "Kanade's own");
                        for n in &own { ui.selectable_value(&mut r.shape, Some(n.clone()), n); }
                        if own.is_empty() { ui.label(RichText::new("Write a script of your own to give it another form").color(t.dim)); }
                    });
                    ui.end_row();
                }
                ui.label("Part");
                ui.horizontal(|ui| {
                    if r.run.is_some() || r.order.is_some() || r.sections { ui.label(RichText::new(if r.sections { "All sections" } else { "All of it" }).color(t.dim)); return }
                    ui.selectable_value(&mut r.part, Stretch::Whole, "All of it");
                    let part = ui.add_enabled(s.p.loop_range.is_some(), Button::selectable(r.part == Stretch::Loop, "The looped part"));
                    if part.clicked() { r.part = Stretch::Loop }
                    part.on_disabled_hover_text("Drag over the bar numbers of the song to loop a part");
                    if let Stretch::Beats { from, to } = r.part { let bar = s.p.beats_per_bar as f64; let _ = ui.selectable_label(true, format!("Bars {:.0} to {:.0}", from / bar + 1.0, to / bar)); }
                });
                if s.p.loop_range.is_none() && r.part == Stretch::Loop { r.part = Stretch::Whole }
                ui.end_row();
                ui.label("At the end");
                if k < 3 { ComboBox::from_id_salt("echo").width(260.0).selected_text(match r.echo { Echo::Keep => "Let it ring out", Echo::OverStart => "Repeat without a seam", Echo::OwnFile => "Stop on the beat, echo in its own file" }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut r.echo, Echo::Keep, "Let it ring out");
                    ui.selectable_value(&mut r.echo, Echo::OverStart, "Repeat without a seam").on_hover_text("Echoes at the end ring over the start");
                    ui.selectable_value(&mut r.echo, Echo::OwnFile, "Stop on the beat, echo in its own file").on_hover_text("For programs that let the echo ring while something else begins");
                }); } else {
                    ui.label(RichText::new("Rings out. These formats cannot repeat without a gap").color(t.dim));
                    r.echo = Echo::Keep;
                }
                ui.end_row();
                if k < 2 {
                    ui.label("Bits");
                    ui.horizontal(|ui| for b in if k == 0 { &[16u8, 24, 32][..] } else { &[16, 24] } { ui.selectable_value(&mut r.bits, *b, format!("{b}")); });
                    if k == 1 && r.bits == 32 { r.bits = 24 }
                } else {
                    ui.label("Quality");
                    ui.add(Slider::new(&mut r.quality, 0.0..=1.0).custom_formatter(|v, _| format!("{:.0} %", v * 100.0)));
                }
                ui.end_row();
                ui.label("Samples per second");
                ui.horizontal(|ui| for v in if k < 3 { &[44100u32, 48000, 96000][..] } else { &[44100, 48000] } { ui.selectable_value(&mut r.rate, *v, format!("{:.1}k", *v as f32 / 1000.0)); });
                if k >= 3 && r.rate > 48000 { r.rate = 48000 }
                ui.end_row();
                ui.label("Loudness");
                ui.horizontal(|ui| {
                    let (mut on, mut l) = (r.loudness.is_some(), r.loudness.unwrap_or(-14.0));
                    ui.checkbox(&mut on, "Bring to");
                    ui.add_enabled(on, DragValue::new(&mut l).range(-36.0..=-6.0).speed(0.1).max_decimals(1).suffix(" LUFS")).on_hover_text("-14 suits streaming, -18 suits music in games. Separate files change by as much as the song does");
                    r.loudness = on.then_some(l);
                });
                ui.end_row();
            });
        });
        if x.running {
            ui.add_space(8.0);
            ui.add(ProgressBar::new(x.progress.load(Relaxed) as f32 / 1000.0).fill(t.accent).desired_height(8.0));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        }
        if let Some(r) = &x.result {
            ui.add_space(8.0);
            Frame::new().fill(t.well).corner_radius(8).inner_margin(12).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ScrollArea::vertical().max_height(150.0).show(ui, |ui| ui.label(RichText::new(r).size(12.5).color(t.dim)));
            });
        }
        if let Some(name) = &mut x.keep {
            ui.add_space(8.0);
            let mut done = false;
            ui.horizontal(|ui| {
                let e = ui.add(TextEdit::singleline(name).hint_text("Name of the recipe").desired_width(260.0));
                done = ui.button("Keep").clicked() || e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            });
            let name = name.trim().to_owned();
            if done && !name.is_empty() {
                x.r.name = name.clone();
                let r = x.r.clone();
                app.edit(s, "Keep an export recipe", |p| { match p.recipes.iter_mut().find(|q| q.name == name) { Some(q) => *q = r, None => p.recipes.push(r) } Ok(()) });
                x.keep = None;
            }
        }
        row(ui, |ui| {
            if x.running {
                if plain(ui, "Stop") { x.stop.store(true, Relaxed) }
            } else {
                ui.add_enabled_ui(x.r.mix || x.r.layers || x.r.tracks, |ui| go |= accent(ui, "Export..."));
                no = plain(ui, "Close");
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if x.keep.is_none() && ui.button("Keep as a recipe...").on_hover_text("Remember these choices with the song, for you and your assistant").clicked() { x.keep = Some(x.r.name.clone()) }
                    if s.p.recipes.iter().any(|r| r.name == x.r.name) && ui.button("Forget").on_hover_text("Remove this recipe from the song").clicked() {
                        let name = std::mem::take(&mut x.r.name);
                        app.edit(s, "Forget an export recipe", |p| { p.recipes.retain(|r| r.name != name); Ok(()) });
                    }
                });
            }
        });
    });
    if x.running {
        app.dialogs.export = Some(x);
        return;
    }
    if no || outside { return }
    if go {
        x.r.tags.retain(|w| !w.trim().is_empty());
        let (r, kind) = (x.r.clone(), KINDS[kind(&x.r)]);
        x.running = true;
        x.result = None;
        x.stop.store(false, Relaxed);
        x.progress.store(0, Relaxed);
        let (studio, id, name, progress, stop) = (app.studio.clone(), s.id, s.p.name.clone(), x.progress.clone(), x.stop.clone());
        app.work("Exporting", move || {
            // The file dialog itself asks before replacing a file.
            Ok(match FileDialog::new().add_filter(kind.0, &[kind.1]).set_file_name(format!("{}.{}", kanade_studio::export::safe(&name), kind.1)).save_file() {
                Some(f) => kanade_studio::export::export(&studio, id, &r, &f.with_extension(kind.1), true, |v| { progress.store((v * 1000.0) as u32, Relaxed); !stop.load(Relaxed) }).unwrap_or_else(|e| e.0),
                None => String::new(),
            })
        }, |app, text| {
            if let Some(x) = &mut app.dialogs.export { (x.running, x.result) = (false, (!text.is_empty()).then_some(text)) }
        });
    }
    app.dialogs.export = Some(x);
}

fn closing(app: &mut App, ui: &Ui) {
    let Some(id) = app.dialogs.closing else { return };
    let Ok(song) = app.studio.song(id) else { app.dialogs.closing = None; return };
    let name = song.lock().project().name.clone();
    let mut done = false;
    done |= modal(ui, "closing", 400.0, |ui| {
        ui.heading(format!("Save \"{name}\" first?"));
        ui.label("It has changes that are not saved.");
        row(ui, |ui| {
            if accent(ui, "Save") { app.save(id, false, false, move |app| app.close(id, true)); done = true; }
            if plain(ui, "Cancel") { done = true }
            if plain(ui, "Don't save") { app.close(id, true); done = true; }
        });
    });
    if done { app.dialogs.closing = None }
}

fn leaving(app: &mut App, ui: &Ui) {
    let unsaved = |app: &App| app.studio.workspace.songs().into_iter().filter(|s| s.lock().is_dirty()).collect::<Vec<_>>();
    if ui.input(|i| i.viewport().close_requested()) && !app.dialogs.leave && !unsaved(app).is_empty() {
        ui.ctx().send_viewport_cmd(ViewportCommand::CancelClose);
        app.dialogs.leaving = true;
    }
    if !app.dialogs.leaving { return }
    let list = unsaved(app);
    let mut stay = false;
    stay |= modal(ui, "leaving", 420.0, |ui| {
        ui.heading("Leave Kanade?");
        ui.label("These songs have changes that are not saved:");
        for s in &list { ui.label(RichText::new(format!("   {}", s.lock().project().name)).family(bold())); }
        row(ui, |ui| {
            if accent(ui, "Save all") {
                for s in &list {
                    app.save(s.id, false, false, |app| {
                        if app.studio.workspace.songs().iter().all(|s| !s.lock().is_dirty()) { app.dialogs.leave = true; app.ctx.send_viewport_cmd(ViewportCommand::Close) }
                    });
                }
                stay = true;
            }
            if plain(ui, "Stay") { stay = true }
            if plain(ui, "Don't save") { app.dialogs.leave = true; ui.ctx().send_viewport_cmd(ViewportCommand::Close); stay = true; }
        });
    });
    if stay { app.dialogs.leaving = false }
}

fn recover(app: &mut App, ui: &Ui) {
    if app.dialogs.recover.is_empty() { return }
    let list = app.dialogs.recover.clone();
    let mut done = false;
    modal(ui, "recover", 440.0, |ui| {
        ui.heading("Kanade ended with unsaved work");
        ui.label(format!("{} of its songs can be brought back. Save them somewhere to keep them.", list.len()));
        row(ui, |ui| {
            if accent(ui, "Bring back") { list.iter().for_each(|f| app.open(f.clone())); done = true; }
            if plain(ui, "Not now") { done = true }
            if plain(ui, "Delete them") { list.iter().for_each(|f| drop(std::fs::remove_file(f))); done = true; }
        });
    });
    if done { app.dialogs.recover.clear() }
}
