//! Groups of tracks that are heard, levelled and exported as one.

use eframe::egui::*;
use kanade_core::{Id, Layer, PALETTE, Passage, Track};
use kanade_studio::When;

use crate::app::{App, Shown};
use crate::dialogs::Rename;
use crate::look::*;

/// How the next scene is entered, and which run is shown.
pub struct Going {
    when: When,
    /// Beats.
    fade: f64,
    run: Option<Id>,
}

impl Default for Going {
    fn default() -> Self {
        Self { when: When::NextBar, fade: 2.0, run: None }
    }
}

const WHENS: [(When, &str); 4] = [(When::Now, "At once"), (When::NextBar, "On the next bar"), (When::NextSection, "At the next section"), (When::NextExit, "Where it may be left")];

/// Puts a track into a new layer and asks for its name.
fn make(app: &mut App, s: &Shown, with: Option<Id>) {
    let made = app.edit(s, "Add a layer", |p| {
        let name = (1..).map(|i| format!("Layer {i}")).find(|n| !p.layers.iter().any(|l| l.name == *n)).unwrap_or_default();
        let id = p.add_layer(&name);
        if let Some(t) = with { p.set_layer(t, Some(id))? }
        Ok((id, name))
    });
    if let Some((id, name)) = made { app.dialogs.rename = Some(Rename::Layer(id, name)) }
}

/// What the menu of a track offers besides the usual: freezing it, and the layers to choose from.
pub fn menu(app: &mut App, ui: &mut Ui, s: &Shown, track: &Track) {
    let mut frozen = track.frozen;
    if ui.checkbox(&mut frozen, "Freeze").on_hover_text("Keeps its sound ready, so that playing it costs nothing. Good for heavy plugins. You can still change it: its sound is kept anew by itself").changed() {
        app.edit(s, if frozen { "Freeze a track" } else { "Unfreeze a track" }, |p| { p.track_mut(track.id)?.frozen = frozen; Ok(()) });
        ui.close();
    }
    ui.menu_button("Layer", |ui| {
        for (id, name) in std::iter::once((None, "None")).chain(s.p.layers.iter().map(|l| (Some(l.id), l.name.as_str()))) {
            if ui.selectable_label(track.layer == id, name).clicked() {
                app.edit(s, "Put a track into a layer", |p| p.set_layer(track.id, id));
                ui.close();
            }
        }
        ui.separator();
        if ui.button("New layer...").clicked() {
            make(app, s, Some(track.id));
            ui.close();
        }
    }).response.on_hover_text("Tracks that belong together, to hear and export as one");
}

/// A small snowflake, bright when the kept sound plays and dim while it is being made.
pub fn flake(ui: &Ui, c: Pos2, track: Id, s: &Shown) {
    let rests = s.status.resting.contains(&track);
    let ink = Stroke::new(1.3, if rests { Color32::from_rgb(140, 200, 240) } else { th().faint });
    for i in 0..3 {
        let d = Vec2::angled(std::f32::consts::FRAC_PI_3 * i as f32 + std::f32::consts::FRAC_PI_2) * 5.5;
        ui.painter().line_segment([c - d, c + d], ink);
    }
    ui.interact(Rect::from_center_size(c, Vec2::splat(16.0)), ui.scope_id().with(("flake", track)), Sense::hover()).on_hover_text(if rests { "Frozen: its kept sound plays, which costs nothing" } else { "Frozen. Its sound is kept as soon as nothing changes for a moment" });
}

pub fn show(app: &mut App, ui: &mut Ui, rect: Rect, s: &Shown) {
    let t = th();
    ui.painter().rect_filled(rect, 0.0, t.panel);
    let body = rect.shrink2(vec2(12.0, 10.0));
    let mut ui = ui.new_child(UiBuilder::new().max_rect(body).id_salt("layers"));
    if s.p.layers.is_empty() {
        let c = body.center();
        label(ui.painter(), "Group tracks that belong together, such as rhythm, melody or voices", c - vec2(0.0, 34.0), Align2::CENTER_CENTER, 14.0, false, t.text, body.width());
        label(ui.painter(), "A layer is heard, levelled and exported as one. The files fit together exactly", c - vec2(0.0, 12.0), Align2::CENTER_CENTER, 12.0, false, t.dim, body.width());
        if button(&ui, Rect::from_center_size(c + vec2(0.0, 20.0), vec2(130.0, 30.0)), "first", "+ Layer", Kind::Accent, 12.5).clicked() { make(app, s, None) }
        return;
    }
    let body = Rect::from_min_max(body.min + vec2(0.0, scenes(app, &mut ui, body, s)), body.max);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(body).id_salt("cards"));
    ScrollArea::horizontal().auto_shrink(false).show(&mut ui, |ui| ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for l in &s.p.layers {
            let (r, _) = ui.allocate_exact_size(vec2(190.0, (body.height() - 8.0).max(120.0)), Sense::hover());
            card(app, ui, r, l, s);
        }
        let (r, _) = ui.allocate_exact_size(vec2(90.0, 30.0), Sense::hover());
        if button(ui, r, "more", "+ Layer", Kind::Ghost, 12.0).clicked() { make(app, s, None) }
    }));
}

fn card(app: &mut App, ui: &mut Ui, r: Rect, l: &Layer, s: &Shown) {
    let (t, c) = (th(), col(l.color));
    let whole = ui.interact(r, ui.scope_id().with(("layer", l.id)), Sense::click());
    let p = ui.painter().clone();
    plate(&p, r, 9.0, t.raised, lift(t.raised, -5), Some(lift(t.line, -4)));
    flat(&p, Rect::from_min_size(r.min + vec2(10.0, 8.0), vec2(r.width() - 20.0, 3.0)), 1.5, c);
    label(&p, &l.name, r.min + vec2(12.0, 26.0), Align2::LEFT_CENTER, 13.5, true, if l.mute { t.faint } else { t.text }, r.width() - 76.0);
    let small = |i: f32| Rect::from_min_size(pos2(r.right() - 60.0 + i * 26.0, r.top() + 17.0), vec2(22.0, 18.0));
    if switch(ui, small(0.0), ("m", l.id), "M", l.mute, t.accent).on_hover_text("Mute").clicked() { app.edit(s, "Mute a layer", |p| { let x = p.layer_mut(l.id)?; x.mute = !x.mute; Ok(()) }); }
    if switch(ui, small(1.0), ("s", l.id), "S", l.solo, WARM).on_hover_text("Hear this layer alone").clicked() { app.edit(s, "Solo a layer", |p| { let x = p.layer_mut(l.id)?; x.solo = !x.solo; Ok(()) }); }
    let mut db = l.gain_db;
    let own: Vec<&Track> = s.p.rows().filter(|k| k.layer == Some(l.id)).collect();
    let level = own.iter().filter_map(|k| app.levels.get(&k.id)).map(|x| x.now[0].max(x.now[1])).fold(0.0, f32::max);
    if slider(ui, ("level", l.id), Rect::from_min_size(r.min + vec2(8.0, 40.0), vec2(r.width() - 16.0, 18.0)), &mut db, level, c).changed() {
        app.drag(s, &format!("layer {}", l.id), &format!("Set the level of {}", l.name), |p| { p.layer_mut(l.id)?.gain_db = db; Ok(()) });
    }
    let list = Rect::from_min_max(r.min + vec2(12.0, 64.0), r.max - vec2(8.0, 34.0));
    let mut inner = ui.new_child(UiBuilder::new().max_rect(list).id_salt(("tracks", l.id)).layout(Layout::top_down(Align::LEFT)));
    ScrollArea::vertical().auto_shrink(false).show(&mut inner, |ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        if own.is_empty() { ui.add(Label::new(RichText::new("No tracks yet. Choose them below").size(11.5).color(t.faint)).wrap()); }
        for k in &own {
            if ui.add(Label::new(RichText::new(&k.name).size(12.0).color(mix(col(k.color), Color32::WHITE, 0.35))).truncate().sense(Sense::click())).clicked() { app.choose(s, k.id) }
        }
    });
    let foot = Rect::from_min_size(pos2(r.left() + 10.0, r.bottom() - 30.0), vec2(76.0, 22.0));
    let pick = button(ui, foot, ("pick", l.id), "Tracks", Kind::Plain, 11.5).on_hover_text("Choose which tracks belong to it");
    Popup::menu(&pick).close_behavior(PopupCloseBehavior::CloseOnClickOutside).width(200.0).show(|ui| ScrollArea::vertical().max_height(340.0).show(ui, |ui| for k in s.p.rows() {
        let mut on = k.layer == Some(l.id);
        let other = k.layer.filter(|x| *x != l.id).and_then(|x| s.p.layer(x).ok()).map_or(String::new(), |x| format!("  (in {})", x.name));
        if ui.checkbox(&mut on, format!("{}{other}", k.name)).changed() { app.edit(s, "Put a track into a layer", |p| p.set_layer(k.id, on.then_some(l.id))); }
    }));
    let need = Rect::from_min_size(pos2(foot.right() + 6.0, foot.top()), vec2(76.0, 22.0));
    if switch(ui, need, ("needed", l.id), "Needed", l.needed, c).on_hover_text("The other layers rely on this one, so it should always play. Programs that read the description know it").clicked() {
        app.edit(s, "Mark a layer as needed", |p| { let x = p.layer_mut(l.id)?; x.needed = !x.needed; Ok(()) });
    }
    if whole.double_clicked() { app.dialogs.rename = Some(Rename::Layer(l.id, l.name.clone())) }
    whole.context_menu(|ui| {
        if ui.button("Rename...").clicked() { app.dialogs.rename = Some(Rename::Layer(l.id, l.name.clone())); ui.close(); }
        if ui.button("Remove").on_hover_text("Its tracks stay").clicked() { app.edit(s, "Remove a layer", |p| p.remove_layer(l.id)); ui.close(); }
    });
}

/// The colour of a scene, wherever it is shown.
fn tint(s: &Shown, scene: Id) -> Color32 {
    col(PALETTE[(s.p.scenes.iter().position(|x| x.id == scene).unwrap_or(0) * 2 + 1) % PALETTE.len()])
}

/// A button for every scene, and the run of scenes below. Returns the height it takes.
fn scenes(app: &mut App, ui: &mut Ui, body: Rect, s: &Shown) -> f32 {
    let t = th();
    let row = Rect::from_min_size(body.min, vec2(body.width(), 28.0));
    let mut line = ui.new_child(UiBuilder::new().max_rect(row).id_salt("scenes").layout(Layout::left_to_right(Align::Center)));
    ScrollArea::horizontal().id_salt("scene row").auto_shrink(false).show(&mut line, |ui| ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new("SCENES").size(10.0).family(bold()).color(t.faint)).on_hover_text("A scene remembers which layers play and how loud. Click one while the song plays");
        for x in &s.p.scenes {
            let (on, c) = (s.status.scene == Some(x.id), tint(s, x.id));
            let b = Button::new(RichText::new(&x.name).size(12.5).color(if on { t.on_accent } else { t.text })).fill(if on { c } else { mix(c, t.panel, 0.8) }).min_size(vec2(64.0, 25.0));
            let r = ui.add(b);
            if r.clicked() { s.live.scene((!on).then_some(x.id), app.going.when, app.going.fade) }
            r.context_menu(|ui| {
                if ui.button("Take over the layers as they are now").clicked() { app.edit(s, "Change a scene", |p| { let l = p.present_levels(); p.scene_mut(x.id)?.levels = l; Ok(()) }); ui.close(); }
                if ui.button("Set the layers like this scene").on_hover_text("To change it: set the layers, adjust them, then take them over").clicked() { app.edit(s, "Set the layers like a scene", |p| p.apply_scene(x.id)); s.live.scene(None, When::Now, 0.0); ui.close(); }
                ui.separator();
                if ui.button("Rename...").clicked() { app.dialogs.rename = Some(Rename::Scene(x.id, x.name.clone())); ui.close(); }
                if ui.button("Remove").clicked() { app.edit(s, "Remove a scene", |p| p.remove_scene(x.id)); ui.close(); }
            });
        }
        if ui.add(Button::new(RichText::new("+ Scene").size(12.0).color(t.dim)).fill(Color32::TRANSPARENT)).on_hover_text("Remembers which layers play now, and how loud. Set the layers below first").clicked() {
            let made = app.edit(s, "Add a scene", |p| {
                let name = (1..).map(|i| format!("Scene {i}")).find(|n| !p.scenes.iter().any(|l| l.name == *n)).unwrap_or_default();
                Ok((p.add_scene(&name), name))
            });
            if let Some((id, name)) = made { app.dialogs.rename = Some(Rename::Scene(id, name)) }
        }
        if s.p.scenes.is_empty() { return }
        ui.add_space(10.0);
        ComboBox::from_id_salt("when").width(140.0).selected_text(WHENS.iter().find(|w| w.0 == app.going.when).map_or("", |w| w.1)).show_ui(ui, |ui| for (w, n) in WHENS { ui.selectable_value(&mut app.going.when, w, n); });
        ui.label(RichText::new("fade").size(12.0).color(t.dim));
        ui.add(DragValue::new(&mut app.going.fade).range(0.0..=64.0).speed(0.05).max_decimals(1).suffix(" beats"));
    }));
    if s.p.scenes.is_empty() { return 36.0 }
    run(app, ui, Rect::from_min_size(body.min + vec2(0.0, 33.0), vec2(body.width(), 30.0)), s);
    72.0
}

/// One run of scenes as a strip: every passage as wide as it is long.
fn run(app: &mut App, ui: &mut Ui, r: Rect, s: &Shown) {
    let t = th();
    let now = app.going.run.filter(|id| s.p.run(*id).is_ok()).or(s.p.runs.first().map(|x| x.id));
    let mut line = ui.new_child(UiBuilder::new().max_rect(r).id_salt("run").layout(Layout::left_to_right(Align::Center)));
    let ui = &mut line;
    ui.spacing_mut().item_spacing.x = 6.0;
    ui.label(RichText::new("RUN").size(10.0).family(bold()).color(t.faint)).on_hover_text("Scenes one after another, while the song repeats underneath. Export it as one piece");
    let bar = s.p.beats_per_bar as f64;
    let fresh = |app: &mut App| {
        let made = app.edit(s, "Add a run of scenes", |p| {
            let name = (1..).map(|i| format!("Run {i}")).find(|n| !p.runs.iter().any(|l| l.name == *n)).unwrap_or_default();
            let list = p.scenes.iter().map(|x| Passage { scene: x.id, beats: 8.0 * bar, fade: 0.0 }).collect();
            Ok(p.add_run(&name, list))
        });
        app.going.run = made;
    };
    let Some(x) = now.and_then(|id| s.p.run(id).ok()) else {
        if ui.add(Button::new(RichText::new("+ Put the scenes in a row").size(12.0).color(t.dim)).fill(Color32::TRANSPARENT)).clicked() { fresh(app) }
        return;
    };
    let playing = s.status.run.filter(|r| r.0 == x.id);
    if ui.add(Button::new(if playing.is_some() { "Stop" } else { "Play" }).min_size(vec2(46.0, 24.0))).clicked() { if playing.is_some() { s.live.stop() } else { s.live.run(x.id) } }
    ComboBox::from_id_salt("run name").width(96.0).selected_text(&x.name).show_ui(ui, |ui| {
        for q in &s.p.runs { if ui.selectable_label(q.id == x.id, &q.name).clicked() { app.going.run = Some(q.id) } }
        ui.separator();
        if ui.selectable_label(false, "New run").clicked() { fresh(app) }
        if ui.selectable_label(false, "Rename...").clicked() { app.dialogs.rename = Some(Rename::Run(x.id, x.name.clone())) }
        if ui.selectable_label(false, "Remove").clicked() { app.edit(s, "Remove a run of scenes", |p| { p.runs.retain(|r| r.id != x.id); Ok(()) }); }
    });
    let all: f64 = x.passages.iter().map(|q| q.beats).sum::<f64>().max(1.0);
    let room = (ui.available_width() - 40.0).max(60.0);
    let (strip, _) = ui.allocate_exact_size(vec2(room, 26.0), Sense::hover());
    let mut at = strip.left();
    for (i, q) in x.passages.iter().enumerate() {
        let w = (q.beats / all) as f32 * room;
        let b = Rect::from_min_size(pos2(at, strip.top()), vec2((w - 2.0).max(3.0), strip.height()));
        at += w;
        let c = tint(s, q.scene);
        let hit = ui.interact(b, ui.scope_id().with(("passage", x.id, i)), Sense::click());
        flat(ui.painter(), b, 5.0, mix(c, t.panel, if hit.hovered() { 0.45 } else { 0.6 }));
        if q.fade > 0.0 {
            let f = (q.fade / q.beats).min(1.0) as f32 * b.width();
            ui.painter().add(Shape::convex_polygon(vec![b.left_top(), b.left_top() + vec2(f, 0.0), b.left_bottom()], alpha(t.panel, 150), Stroke::NONE));
        }
        let name = s.p.scene(q.scene).map_or("?", |z| z.name.as_str());
        label(ui.painter(), format!("{name}  {}", bars(q.beats, bar)), b.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, 11.5, false, t.text, b.width() - 12.0);
        Popup::menu(&hit).close_behavior(PopupCloseBehavior::CloseOnClickOutside).width(210.0).show(|ui| {
            let (mut long, mut fade) = (q.beats / bar, q.fade);
            let mut to = q.scene;
            Grid::new("passage").num_columns(2).show(ui, |ui| {
                ui.label("Scene");
                ComboBox::from_id_salt("which").selected_text(name).show_ui(ui, |ui| for z in &s.p.scenes { ui.selectable_value(&mut to, z.id, &z.name); });
                ui.end_row();
                ui.label("Lasts");
                ui.add(DragValue::new(&mut long).range(0.25..=999.0).speed(0.05).max_decimals(2).suffix(" bars"));
                ui.end_row();
                ui.label("Fade into it");
                ui.add(DragValue::new(&mut fade).range(0.0..=q.beats).speed(0.05).max_decimals(1).suffix(" beats"));
                ui.end_row();
            });
            let new = Passage { scene: to, beats: long * bar, fade: fade.min(long * bar) };
            if (new.beats - q.beats).abs() > 1e-9 || new.fade != q.fade || new.scene != q.scene {
                app.drag(s, &format!("passage {} {i}", x.id), "Change a run of scenes", |p| { if let Some(z) = p.run_mut(x.id)?.passages.get_mut(i) { *z = new } Ok(()) });
            }
            ui.horizontal(|ui| {
                let swap = |app: &mut App, a: usize, b: usize| { app.edit(s, "Change a run of scenes", |p| { p.run_mut(x.id)?.passages.swap(a, b); Ok(()) }); };
                if ui.add_enabled(i > 0, Button::new("Earlier")).clicked() { swap(app, i - 1, i); ui.close() }
                if ui.add_enabled(i + 1 < x.passages.len(), Button::new("Later")).clicked() { swap(app, i, i + 1); ui.close() }
                if ui.button("Remove").clicked() { app.edit(s, "Change a run of scenes", |p| { p.run_mut(x.id)?.passages.remove(i); Ok(()) }); ui.close() }
            });
        });
    }
    if let Some((_, beat)) = playing { ui.painter().vline(strip.left() + ((beat / all) as f32).min(1.0) * room, strip.y_range(), Stroke::new(1.5, t.text)); }
    let add = ui.add(Button::new("+").min_size(vec2(26.0, 24.0))).on_hover_text("Add a scene to the run");
    Popup::menu(&add).show(|ui| for z in &s.p.scenes {
        if ui.button(&z.name).clicked() { app.edit(s, "Change a run of scenes", |p| { p.run_mut(x.id)?.passages.push(Passage { scene: z.id, beats: 8.0 * bar, fade: 0.0 }); Ok(()) }); ui.close() }
    });
}

fn bars(beats: f64, bar: f64) -> String {
    let n = beats / bar;
    if (n - n.round()).abs() < 1e-6 { format!("{n:.0}") } else { format!("{n:.2}") }
}
