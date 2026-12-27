//! Where the parts of the window are: side by side, behind each other, or in windows of their own.

use eframe::egui::{self, *};
use egui_dock::tab_viewer::OnCloseResponse;
use egui_dock::{DockArea, DockState, NodeIndex, NodePath, TabViewer};
use serde::{Deserialize, Serialize};

use crate::app::{App, Shown, Tab};
use crate::look::*;
use crate::{browser, collection, comments, helper, layers, mixer, roll, sound, timeline};

pub const ALL: [Tab; 13] = [Tab::Playlist, Tab::Roll, Tab::Mixer, Tab::Sound, Tab::Nodes, Tab::Layers, Tab::Browser, Tab::Collection, Tab::Helper, Tab::Comments, Tab::Ideas, Tab::Versions, Tab::Scripts];

impl Tab {
    pub fn name(self) -> &'static str {
        match self {
            Self::Playlist => "Song",
            Self::Roll => "Piano roll",
            Self::Mixer => "Mixer",
            Self::Sound => "Sound",
            Self::Nodes => "Sound editor",
            Self::Layers => "Layers",
            Self::Browser => "Browser",
            Self::Collection => "Collection",
            Self::Ideas => "Ideas",
            Self::Versions => "Versions",
            Self::Scripts => "Scripts",
            Self::Helper => "Helper",
            Self::Comments => "Comments",
            Self::Extension(n) => n.title(),
        }
    }
    fn about(self) -> &'static str {
        match self {
            Self::Playlist => "What plays when. Each row is a track with one sound",
            Self::Roll => "Write the notes of a track (F5)",
            Self::Mixer => "How loud everything is, and effects such as reverb (F6)",
            Self::Sound => "What the chosen track sounds like (F7)",
            Self::Nodes => "Build a sound or an effect from nodes and wires (F4)",
            Self::Layers => "Groups of tracks, heard and exported as one (F8)",
            Self::Browser => "Instruments, effects and sounds to drag into the song",
            Self::Scripts => "Small programs that work on the song: many changes at once, rhythms, curves, sounds of your own",
            Self::Ideas => "What assistants offer. Try every change in your song, then keep what you like",
            Self::Versions => "How the song was before, and alternatives for parts of it",
            Self::Collection => "Songs that belong together, and the melodies, sounds and styles they share",
            Self::Helper => "Ideas for chords, and a look over your notes",
            Self::Extension(_) => "The panel of an extension",
            Self::Comments => "What you and your assistant say about parts of the song",
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct Layout {
    docks: DockState<Tab>,
    /// In windows of their own.
    #[serde(default)]
    out: Vec<Tab>,
}

impl Default for Layout {
    fn default() -> Self {
        let mut docks = DockState::new(vec![Tab::Playlist]);
        let main = docks.main_surface_mut();
        let [song, side] = main.split_left(NodeIndex::root(), 0.17, vec![Tab::Browser, Tab::Collection]);
        main.split_below(song, 0.52, vec![Tab::Roll, Tab::Mixer, Tab::Sound, Tab::Nodes, Tab::Layers]);
        main.split_below(side, 0.5, vec![Tab::Helper, Tab::Comments]);
        Self { docks, out: vec![] }
    }
}

impl Layout {
    pub fn read(v: Option<&serde_json::Value>) -> Self {
        let mut l: Self = v.and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
        // It opens by itself when there is something in it.
        l.hide(Tab::Ideas);
        l
    }
    pub fn has(&self, t: Tab) -> bool {
        self.out.contains(&t) || self.docks.find_tab(&t).is_some()
    }
    /// Brings a part to the front, adding it when it is not there.
    pub fn reveal(&mut self, ctx: &Context, t: Tab) {
        if self.out.contains(&t) {
            ctx.send_viewport_cmd_to(viewport(t), ViewportCommand::Focus);
        } else if let Some(path) = self.docks.find_tab(&t) {
            let _ = self.docks.set_active_tab(path);
        } else {
            self.put(t, ctx.content_rect().width());
        }
    }
    /// Beside the parts it usually lies with.
    fn put(&mut self, t: Tab, wide: f32) {
        let friends: &[Tab] = match t {
            Tab::Comments => &[Tab::Versions, Tab::Helper, Tab::Browser],
            Tab::Versions => &[Tab::Comments, Tab::Helper, Tab::Browser],
            Tab::Collection => &[Tab::Browser, Tab::Helper, Tab::Comments],
            Tab::Browser | Tab::Helper => &[Tab::Browser, Tab::Collection, Tab::Helper, Tab::Comments],
            Tab::Playlist | Tab::Ideas => &[],
            _ => &[Tab::Roll, Tab::Mixer, Tab::Sound, Tab::Nodes, Tab::Layers],
        };
        let near = friends.iter().filter(|f| **f != t).find_map(|f| self.docks.find_main_surface_tab(f));
        let main = self.docks.main_surface_mut();
        match near {
            Some((node, _)) => { main.set_focused_node(node); main.push_to_focused_leaf(t); }
            None if main.is_empty() => main.push_to_first_leaf(t),
            None => match t {
                Tab::Browser | Tab::Collection | Tab::Helper | Tab::Comments | Tab::Versions => { main.split_left(NodeIndex::root(), 0.17, vec![t]); }
                // Beside the whole song, as wide as its texts need. The number is what the others keep.
                Tab::Ideas => { main.split_right(NodeIndex::root(), 1.0 - (350.0 / wide.max(1.0)).clamp(0.12, 0.45), vec![t]); }
                Tab::Playlist => { main.split_above(NodeIndex::root(), 0.5, vec![t]); }
                _ => { main.split_below(NodeIndex::root(), 0.55, vec![t]); }
            },
        }
        if let Some(path) = self.docks.find_tab(&t) { let _ = self.docks.set_active_tab(path); }
    }
    pub fn hide(&mut self, t: Tab) {
        self.out.retain(|x| *x != t);
        if let Some(path) = self.docks.find_tab(&t) { self.docks.remove_tab(path); }
    }
    pub fn take_out(&mut self, t: Tab) {
        self.hide(t);
        self.out.push(t);
    }
}

fn viewport(t: Tab) -> ViewportId {
    ViewportId::from_hash_of(("part", t))
}

struct Parts<'a> {
    app: &'a mut App,
    s: &'a Shown,
    out: Vec<Tab>,
}

fn draw(app: &mut App, ui: &mut Ui, t: Tab, s: &Shown) {
    let rect = ui.max_rect();
    app.places.insert(t, rect);
    let mut c = ui.new_child(UiBuilder::new().max_rect(rect).id_salt(t));
    c.set_clip_rect(rect.intersect(ui.clip_rect()));
    // Too small to show anything useful, and to calculate with.
    if rect.width() < 60.0 || rect.height() < 60.0 { return }
    match t {
        Tab::Playlist => timeline::show(app, &mut c, rect, s),
        Tab::Roll => { let s = app.wide(s); let r = crate::ideas::above(&c, rect, &s, ""); roll::show(app, &mut c, r, &s) }
        Tab::Mixer => mixer::show(app, &mut c, rect, s),
        Tab::Sound => { let track = app.view(s).track; let there = app.side(s, track, kanade_core::Side::Sound); let r = crate::ideas::above(&c, rect, &there, if s.p.track(track).is_ok() { "This sound" } else { "" }); sound::show(app, &mut c, r, &there, s) }
        Tab::Nodes => { let track = app.view(s).track; let known = s.p.track(track).is_ok(); let s = app.in_nodes(s); let r = crate::ideas::above(&c, rect, &s, if known { "This sound" } else { "" }); crate::nodes::show(app, &mut c, r, &s) }
        Tab::Browser => browser::show(app, &mut c, rect, Some(s)),
        Tab::Collection => collection::show(app, &mut c, rect, s),
        Tab::Layers => layers::show(app, &mut c, rect, s),
        Tab::Helper => helper::show(app, &mut c, rect, s),
        Tab::Comments => comments::show(app, &mut c, rect, s),
        Tab::Ideas => crate::ideas::show(app, &mut c, rect, s),
        Tab::Versions => crate::versions::show(app, &mut c, rect, s),
        Tab::Scripts => crate::scripts::show(app, &mut c, rect, s),
        Tab::Extension(n) => crate::panels::show(app, &mut c, rect, s, n),
    }
}

impl TabViewer for Parts<'_> {
    type Tab = Tab;
    fn id(&mut self, t: &mut Tab) -> egui::Id {
        egui::Id::unique(("dock", *t))
    }
    fn title(&mut self, t: &mut Tab) -> WidgetText {
        t.name().into()
    }
    fn ui(&mut self, ui: &mut Ui, t: &mut Tab) {
        draw(self.app, ui, *t, self.s);
    }
    fn on_tab_button(&mut self, t: &mut Tab, r: &Response) {
        r.clone().on_hover_text(format!("{}\nDrag it to move this part. Right-click to give it a window of its own", t.about()));
    }
    fn context_menu(&mut self, ui: &mut Ui, t: &mut Tab, _: NodePath) {
        if ui.button("Open in its own window").clicked() { self.out.push(*t); ui.close(); }
    }
    fn on_close(&mut self, _: &mut Tab) -> OnCloseResponse {
        OnCloseResponse::Close
    }
    fn scroll_bars(&self, _: &Tab) -> [bool; 2] {
        [false, false]
    }
    fn clear_background(&self, _: &Tab) -> bool {
        false
    }
}

fn style(ui: &Ui) -> egui_dock::Style {
    let t = th();
    let mut s = egui_dock::Style::from_egui(ui.style());
    s.dock_area_padding = None;
    s.main_surface_border_stroke = Stroke::NONE;
    s.separator.width = 4.0;
    s.separator.extra_interact_width = 4.0;
    (s.separator.color_idle, s.separator.color_hovered, s.separator.color_dragged) = (lift(t.bg, -8), mix(t.accent, t.bg, 0.4), t.accent);
    s.tab_bar.bg_fill = lift(t.bg, -3);
    s.tab_bar.height = 30.0;
    s.tab_bar.hline_color = lift(t.bg, -8);
    s.tab_bar.corner_radius = CornerRadius::ZERO;
    s.tab.hline_below_active_tab_name = false;
    s.tab.tab_body.inner_margin = Margin::ZERO;
    s.tab.tab_body.stroke = Stroke::NONE;
    s.tab.tab_body.corner_radius = CornerRadius::ZERO;
    s.tab.tab_body.bg_fill = t.panel;
    let round = CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 };
    let look = |x: &mut egui_dock::TabInteractionStyle, fill, ink| (x.bg_fill, x.text_color, x.outline_color, x.corner_radius) = (fill, ink, Color32::TRANSPARENT, round);
    look(&mut s.tab.active, t.panel, t.text);
    look(&mut s.tab.active_with_kb_focus, t.panel, t.text);
    look(&mut s.tab.focused, t.panel, t.accent);
    look(&mut s.tab.focused_with_kb_focus, t.panel, t.accent);
    look(&mut s.tab.inactive, Color32::TRANSPARENT, t.dim);
    look(&mut s.tab.inactive_with_kb_focus, Color32::TRANSPARENT, t.dim);
    look(&mut s.tab.hovered, lift(t.panel, 10), t.text);
    s.buttons.close_tab_bg_fill = lift(t.panel, 18);
    s.overlay.selection_color = alpha(t.accent, 70);
    s.overlay.button_color = t.dim;
    s
}

pub fn show(app: &mut App, ui: &mut Ui, rect: Rect, s: &Shown) {
    let mut l = std::mem::take(&mut app.layout);
    if let Some(t) = app.view(s).tab.take() { l.reveal(ui.ctx(), t) }
    app.places.clear();
    // What leaves the docks now was drawn there already; its own window begins with the next frame.
    let windows = l.out.clone();
    let mut parts = Parts { app, s, out: vec![] };
    let style = style(ui);
    ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
        DockArea::new(&mut l.docks).id(egui::Id::unique("docks")).style(style).show_leaf_close_all_buttons(false).show_leaf_collapse_buttons(false).show_inside(ui, &mut parts);
    });
    let out = parts.out;
    out.into_iter().for_each(|t| l.take_out(t));
    // A part that was dropped beside all others gets a real window.
    if !ui.input(|i| i.pointer.any_down()) {
        let loose: Vec<Tab> = l.docks.iter_all_tabs().filter(|(p, _)| !p.surface.is_main()).map(|(_, t)| *t).collect();
        loose.into_iter().for_each(|t| l.take_out(t));
    }
    for t in windows {
        let title = format!("{} - {}", t.name(), s.p.name);
        let builder = ViewportBuilder::default().with_title(title.clone()).with_inner_size([1000.0, 560.0]).with_min_inner_size([240.0, 200.0]);
        let back = ui.ctx().show_viewport_immediate(viewport(t), builder, |ui, _| {
            crate::embed::learn(ui.ctx().viewport_id(), &title);
            app.watch_mouse(ui);
            ui.painter().rect_filled(ui.max_rect(), 0.0, th().panel);
            app.keys(s);
            draw(app, ui, t, s);
            app.carried(ui);
            ui.input(|i| i.viewport().close_requested())
        });
        if back {
            l.hide(t);
            l.put(t, ui.ctx().content_rect().width());
        }
    }
    if l.out.iter().any(|t| !app.places.contains_key(t)) { ui.ctx().request_repaint() }
    app.layout = l;
}
