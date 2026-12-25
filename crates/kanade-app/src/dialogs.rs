//! Questions the window asks: names, export, and what to do with unsaved work.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use eframe::egui::*;
use kanade_core::{Id, SongId};
use kanade_studio::tools::{self, Export};

use crate::files::FileDialog;
use crate::app::{App, Shown};
use crate::look::*;

pub enum Rename {
    Track(Id, String),
    Pattern(Id, String),
    Marker(f64, String),
}

#[derive(Default)]
pub struct Dialogs {
    pub settings: bool,
    /// Which group of them is shown.
    pub group: usize,
    devices: Option<(Vec<String>, Vec<String>)>,
    pub rename: Option<Rename>,
    pub closing: Option<SongId>,
    pub recover: Vec<PathBuf>,
    export: Option<Exporting>,
    details: Option<(String, String, String, u32)>,
    leaving: bool,
    leave: bool,
}

struct Exporting {
    kind: usize,
    quality: f32,
    bits: u8,
    rate: u32,
    loud: bool,
    loudness: f64,
    part: bool,
    seamless: bool,
    stems: bool,
    /// The button was pressed.
    go: bool,
    progress: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    running: bool,
    result: Option<String>,
}

impl Dialogs {
    pub fn open(&self) -> bool {
        self.settings || self.rename.is_some() || self.closing.is_some() || !self.recover.is_empty() || self.export.is_some() || self.details.is_some() || self.leaving
    }
    pub fn start_export(&mut self, s: &Shown) {
        if self.export.is_none() {
            self.export = Some(Exporting { kind: 0, quality: 0.8, bits: 24, rate: 48000, loud: false, loudness: -14.0, part: s.p.loop_range.is_some(), seamless: false, stems: false, go: false, progress: Default::default(), stop: Default::default(), running: false, result: None });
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

fn modal(ui: &Ui, id: &str, width: f32, content: impl FnOnce(&mut Ui)) -> bool {
    let t = th();
    let frame = Frame::new().fill(t.raised).stroke(Stroke::new(1.0, t.line)).corner_radius(12).inner_margin(22).shadow(eframe::egui::epaint::Shadow { offset: [0, 14], blur: 44, spread: 0, color: Color32::from_black_alpha(170) });
    Modal::new(eframe::egui::Id::unique(id)).frame(frame).backdrop_color(Color32::from_black_alpha(120)).show(ui.ctx(), |ui| {
        ui.set_width(width);
        content(ui)
    }).should_close()
}

fn accent(ui: &mut Ui, text: &str) -> bool {
    let t = th();
    ui.add(Button::new(RichText::new(text).color(t.on_accent).family(bold())).fill(t.accent).min_size(vec2(96.0, 32.0))).clicked()
}
fn plain(ui: &mut Ui, text: &str) -> bool {
    ui.add(Button::new(text).min_size(vec2(84.0, 32.0))).clicked()
}
/// Buttons at the right end, the main one last.
fn row(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    ui.add_space(12.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Layout::right_to_left(Align::Center), content);
}

pub fn show(app: &mut App, ui: &mut Ui, s: Option<&Shown>) {
    leaving(app, ui);
    closing(app, ui);
    recover(app, ui);
    settings(app, ui);
    let Some(s) = s else { return };
    rename(app, ui, s);
    details(app, ui, s);
    export(app, ui, s);
}

/// The groups of the settings, each with its name and what it is about.
const GROUPS: [(&str, &str); 6] = [
    ("Sound", "Where you hear Kanade, and what it records from"),
    ("Performance", "How much of the computer Kanade may use"),
    ("Look", "Colours and movement"),
    ("Folders", "Where Kanade finds sounds and plugins"),
    ("Assistants", "Let an AI assistant work in Kanade with you"),
    ("Keys", "The most useful keys and mouse moves"),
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
        let (list, page) = (150.0, vec2(720.0 - 150.0 - 22.0, 380.0));
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 22.0;
            ui.allocate_ui_with_layout(vec2(list, page.y), Layout::top_down(Align::LEFT), |ui| {
                ui.set_width(list);
                ui.spacing_mut().item_spacing.y = 4.0;
                for (i, (name, _)) in GROUPS.iter().enumerate() {
                    let (r, b) = ui.allocate_exact_size(vec2(list, 32.0), Sense::click());
                    let here = app.dialogs.group == i;
                    if here || b.hovered() { flat(ui.painter(), r, 7.0, if here { mix(t.accent, t.raised, 0.78) } else { lift(t.raised, 8) }) }
                    label(ui.painter(), *name, r.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, 13.5, here, if here { t.text } else { t.dim }, list - 20.0);
                    if b.clicked() { app.dialogs.group = i }
                }
            });
            ui.allocate_ui_with_layout(page, Layout::top_down(Align::LEFT), |ui| {
                ui.set_min_size(page);
                let group = app.dialogs.group.min(GROUPS.len() - 1);
                ui.label(RichText::new(GROUPS[group].1).color(t.dim));
                ui.add_space(10.0);
                ScrollArea::vertical().id_salt(("settings page", group)).auto_shrink(false).show(ui, |ui| match group {
                    0 => sound_page(ui, &mut x, &outs, &ins),
                    1 => performance_page(ui, &mut x),
                    2 => {
                        for (i, t) in THEMES.iter().enumerate() { ui.radio_value(&mut x.theme, i, t.name); }
                        ui.add_space(10.0);
                        ui.checkbox(&mut x.follow, "Scroll along with the song while it plays");
                    }
                    3 => folders_page(app, ui, &mut x),
                    4 => assistants_page(app, ui),
                    _ => keys_page(ui),
                });
            });
        });
        row(ui, |ui| done |= accent(ui, "Done"));
    });
    if x != app.settings {
        if x.theme != theme { apply(ui.ctx(), THEMES[x.theme]) }
        if x.plugin_folders != app.settings.plugin_folders { app.browser.look_again() }
        app.settings = x;
        app.save_settings();
    }
    if done { (app.dialogs.settings, app.dialogs.devices) = (false, None) }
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
    setting(ui, "Processor cores for exports", "Shared by everything heavy: exports, separate track files and the listening checks of assistants. When all are busy, the next export waits its turn. More cores help most when you export every track as its own file. A single file always takes one.", |ui| {
        ui.horizontal(|ui| {
            let mut own = x.cores.is_some();
            let mut n = x.cores();
            let slide = ui.add_enabled(own, Slider::new(&mut n, 1..=all).text(format!("of {all}")));
            if ui.checkbox(&mut own, "Choose myself").changed() || slide.changed() { x.cores = own.then_some(n) }
        });
    });
    const SPEEDS: [(Option<u32>, &str); 4] = [(None, "Chosen by Windows"), (Some(256), "Quick (needs a fast computer)"), (Some(1024), "Balanced"), (Some(4096), "Safe (if the sound crackles)")];
    setting(ui, "Response", "How soon a key sounds after you press it. If the sound crackles while a song plays, choose a safer one.", |ui| {
        let now = SPEEDS.iter().find(|b| b.0 == x.block).map_or_else(|| format!("{} samples", x.block.unwrap_or(0)), |b| b.1.into());
        ComboBox::from_id_salt("block").width(300.0).selected_text(now).show_ui(ui, |ui| for (n, name) in SPEEDS { ui.selectable_value(&mut x.block, n, name); });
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
    let exe = std::env::current_exe().map(|e| e.display().to_string()).unwrap_or_default();
    let mut line = |ui: &mut Ui, name: &str, about: &str, text: String| setting(ui, name, about, |ui| {
        ui.horizontal(|ui| {
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(text.clone());
                app.toast("Copied", false);
            }
            ui.add(Label::new(RichText::new(&text).monospace().size(12.0)).truncate()).on_hover_text(&text);
        });
    });
    line(ui, "Claude Code", "Run this once in a terminal. Assistants then see the same songs as this window, and every change they make can be undone.", format!("claude mcp add --scope user kanade -- \"{exe}\" mcp"));
    line(ui, "Other assistants", "For any program that speaks MCP: the command that connects it, and its argument", format!("\"{exe}\" mcp"));
}

fn keys_page(ui: &mut Ui) {
    const KEYS: [(&str, &[(&str, &str)]); 4] = [
        ("Everywhere", &[("Space", "Play or stop"), ("Ctrl+Z, Ctrl+Y", "Undo, redo"), ("Ctrl+S", "Save"), ("F5, F6, F7", "Piano roll, mixer, sound")]),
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
    let (title, text) = match &mut r {
        Rename::Track(_, x) => ("Track", x),
        Rename::Pattern(_, x) => ("Pattern", x),
        Rename::Marker(_, x) => ("Marker", x),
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
            ok |= accent(ui, "Rename");
            no |= plain(ui, "Cancel");
        });
    });
    if ok || no { ui.ctx().data_mut(|d| d.remove::<bool>(eframe::egui::Id::unique("rename fresh"))) }
    if ok {
        app.edit(s, "Rename", |p| {
            match &r {
                Rename::Track(i, x) => p.track_mut(*i)?.name = x.clone(),
                Rename::Pattern(i, x) => p.pattern_mut(*i)?.name = x.clone(),
                Rename::Marker(at, x) => if let Some(m) = p.markers.iter_mut().find(|m| m.beat == *at) { m.name = x.clone() },
            }
            Ok(())
        });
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
    let outside = modal(ui, "export", 460.0, |ui| {
        ui.heading(format!("Export \"{}\"", s.p.name));
        ui.add_space(8.0);
        ui.add_enabled_ui(!x.running, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (i, k) in KINDS.iter().enumerate() {
                    if ui.add_sized([86.0, 32.0], Button::selectable(x.kind == i, k.0)).clicked() { x.kind = i }
                }
            });
            ui.label(RichText::new(KINDS[x.kind].2).color(t.dim).size(12.5));
            ui.add_space(6.0);
            Grid::new("export").num_columns(2).spacing(vec2(16.0, 10.0)).show(ui, |ui| {
                if x.kind < 2 {
                    ui.label("Bits");
                    ui.horizontal(|ui| for b in if x.kind == 0 { &[16u8, 24, 32][..] } else { &[16, 24] } { ui.selectable_value(&mut x.bits, *b, format!("{b}")); });
                    if x.kind == 1 && x.bits == 32 { x.bits = 24 }
                } else {
                    ui.label("Quality");
                    ui.add(Slider::new(&mut x.quality, 0.0..=1.0).custom_formatter(|v, _| format!("{:.0} %", v * 100.0)));
                }
                ui.end_row();
                ui.label("Samples per second");
                ui.horizontal(|ui| for r in if x.kind < 3 { &[44100u32, 48000, 96000][..] } else { &[44100, 48000] } { ui.selectable_value(&mut x.rate, *r, format!("{:.1}k", *r as f32 / 1000.0)); });
                if x.kind >= 3 && x.rate > 48000 { x.rate = 48000 }
                ui.end_row();
                ui.label("Loudness");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut x.loud, "Bring to");
                    ui.add_enabled(x.loud, DragValue::new(&mut x.loudness).range(-36.0..=-6.0).speed(0.1).max_decimals(1).suffix(" LUFS")).on_hover_text("-14 suits streaming, -18 suits music in games");
                });
                ui.end_row();
            });
            ui.add_space(4.0);
            if s.p.loop_range.is_some() { ui.checkbox(&mut x.part, "Only the looped part"); }
            ui.add_enabled(x.kind < 3, Checkbox::new(&mut x.seamless, "Repeats without a seam")).on_hover_text("Echoes at the end ring over the start").on_disabled_hover_text("MP3 and M4A always add a short silence");
            ui.checkbox(&mut x.stems, "Also every track as its own file");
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
        row(ui, |ui| {
            if x.running {
                if plain(ui, "Stop") { x.stop.store(true, Relaxed) }
            } else {
                go |= accent(ui, "Export...");
                no = plain(ui, "Close");
            }
        });
    });
    if x.running {
        app.dialogs.export = Some(x);
        return;
    }
    if no || outside { return }
    if go {
        let kind = KINDS[x.kind];
        let range = if x.part { s.p.loop_range } else { None };
        let mut order = Export { song: s.id, path: PathBuf::new(), from: range.map(|r| r.0), to: range.map(|r| r.1), rate: Some(x.rate), bits: (x.kind < 2).then_some(x.bits), quality: Some(x.quality), loudness: x.loud.then_some(x.loudness), seamless_loop: x.seamless && x.kind < 3, stems: x.stems, overwrite: true };
        x.running = true;
        x.result = None;
        x.stop.store(false, Relaxed);
        x.progress.store(0, Relaxed);
        let (studio, name, progress, stop) = (app.studio.clone(), s.p.name.clone(), x.progress.clone(), x.stop.clone());
        app.work("Exporting", move || {
            // The file dialog itself asks before replacing a file.
            let safe: String = name.chars().filter(|c| !"\\/:*?\"<>|".contains(*c)).collect();
            let r = match FileDialog::new().add_filter(kind.0, &[kind.1]).set_file_name(format!("{safe}.{}", kind.1)).save_file() {
                Some(f) => {
                    order.path = f.with_extension(kind.1);
                    tools::export(&studio, &order, |v| { progress.store((v * 1000.0) as u32, Relaxed); !stop.load(Relaxed) }).unwrap_or_else(|e| e.0)
                }
                None => String::new(),
            };
            Ok(r)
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
