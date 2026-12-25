//! Groups of tracks that are heard, levelled and exported as one.

use eframe::egui::*;
use kanade_core::{Id, Layer, Track};

use crate::app::{App, Shown};
use crate::dialogs::Rename;
use crate::look::*;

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
