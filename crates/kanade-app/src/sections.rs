//! The sections of a song, and the orders they can be played in.

use eframe::egui::*;
use kanade_core::{Id, Marker, Role};

use crate::app::{App, Shown};
use crate::dialogs::Rename;
use crate::look::*;

/// The window for orders, while it is open.
#[derive(Default)]
pub struct Orders {
    pub open: bool,
    order: Option<Id>,
}

/// What a right-click on the ruler offers for sections. `beat` lies under the mouse, `near` is the marker before it.
pub fn menu(app: &mut App, ui: &mut Ui, s: &Shown, beat: f64, near: Option<usize>) {
    let bar = s.p.beats_per_bar as f64;
    let at = (beat / bar).round() * bar;
    if ui.button("Begin a section here").on_hover_text("It lasts until the next one").clicked() {
        app.edit(s, "Begin a section", |p| {
            p.markers.retain(|m| m.beat != at);
            p.markers.push(Marker { beat: at, name: "Part".into(), role: None });
            p.markers.sort_by(|a, b| a.beat.total_cmp(&b.beat));
            Ok(())
        });
        app.dialogs.rename = Some(Rename::Marker(at, "Part".into()));
    }
    if let Some(m) = near.and_then(|i| s.p.markers.get(i)) {
        ui.separator();
        ui.menu_button(format!("What \"{}\" is for", m.name), |ui| for (r, text) in [(None, "Nothing special"), (Some(Role::Once), "Plays once, such as a beginning"), (Some(Role::Repeat), "Made to repeat"), (Some(Role::Bridge), "Leads to another part"), (Some(Role::Ending), "Ends the song")] {
            if ui.selectable_label(m.role == r, text).clicked() {
                let b = m.beat;
                app.edit(s, "Change a section", |p| { p.markers.iter_mut().filter(|x| x.beat == b).for_each(|x| x.role = r); Ok(()) });
                ui.close();
            }
        });
        if ui.button("Repeat only this one").on_hover_text("Sets the loop to it").clicked() && let Some(x) = s.p.sections().into_iter().find(|x| x.from == m.beat) {
            app.edit(s, "Set the loop", |p| { p.loop_range = Some((x.from, x.to)); Ok(()) });
        }
        if ui.button(format!("Rename \"{}\"...", m.name)).clicked() { app.dialogs.rename = Some(Rename::Marker(m.beat, m.name.clone())) }
        if ui.button(format!("Remove \"{}\"", m.name)).on_hover_text("Only the mark. The music stays").clicked() { let b = m.beat; app.edit(s, "Remove a section", |p| { p.markers.retain(|x| x.beat != b); Ok(()) }); }
    }
    ui.separator();
    let has = s.p.exits.contains(&at);
    if ui.button(if has { "The music may no longer be left here" } else { "The music may be left here" }).on_hover_text("For whoever plays this song piece by piece, such as a game or a live set").clicked() {
        app.edit(s, "Change where the music may be left", |p| { if has { p.exits.retain(|x| *x != at) } else { p.exits.push(at); p.exits.sort_by(f64::total_cmp) } Ok(()) });
    }
    if !s.p.markers.is_empty() && ui.button("Other orders of the sections...").clicked() { app.orders.open = true }
}

/// The marks in the ruler.
pub fn marks(p: &Painter, s: &Shown, ruler: Rect, x_of: impl Fn(f64) -> f32) {
    let t = th();
    for m in &s.p.markers {
        let x = x_of(m.beat);
        p.vline(x, ruler.top() + 2.0..=ruler.bottom(), Stroke::new(1.5, t.accent));
        let r = label(p, &m.name, pos2(x + 6.0, ruler.top() + 10.0), Align2::LEFT_CENTER, 11.0, true, t.accent, 200.0);
        if let Some(o) = m.role { label(p, o.name(), pos2(r.right() + 6.0, ruler.top() + 10.0), Align2::LEFT_CENTER, 10.0, false, t.dim, 80.0); }
    }
    for x in &s.p.exits {
        let (x, y) = (x_of(*x), ruler.bottom());
        triangle(p, [pos2(x - 4.5, y - 8.0), pos2(x + 4.5, y - 8.0), pos2(x, y - 1.0)], GOOD);
    }
}

/// The window in which sections are put in a row.
pub fn window(app: &mut App, ctx: &Context, s: &Shown) {
    if !app.orders.open { return }
    let mut open = true;
    Window::new("Orders of the sections").open(&mut open).default_width(560.0).default_pos(ctx.content_rect().center() - vec2(280.0, 120.0)).resizable(true).collapsible(false).show(ctx, |ui| content(app, ui, s));
    app.orders.open = open;
}

fn content(app: &mut App, ui: &mut Ui, s: &Shown) {
    let t = th();
    let all = s.p.sections();
    let Some(now) = app.orders.order.filter(|i| s.p.order(*i).is_ok()).or(s.p.orders.first().map(|o| o.id)) else {
        ui.label("Play the sections in another order without copying anything: a longer version, a short one, a loop with an ending.");
        ui.add_space(6.0);
        if ui.button("Make an order").clicked() { app.orders.order = fresh(app, s) }
        return;
    };
    let Ok(o) = s.p.order(now) else { return };
    let playing = s.status.order.filter(|x| x.0 == now).map(|x| x.1);
    let change = |app: &mut App, f: &dyn Fn(&mut Vec<String>)| { app.edit(s, "Change an order of sections", |p| { f(&mut p.order_mut(now)?.sections); Ok(()) }); };
    ui.horizontal(|ui| {
        if ui.add_enabled(!o.sections.is_empty(), Button::new(if playing.is_some() { "Stop" } else { "Play" }).min_size(vec2(56.0, 26.0))).clicked() { if playing.is_some() { s.live.stop() } else { s.live.order(now) } }
        ComboBox::from_id_salt("order").selected_text(&o.name).show_ui(ui, |ui| for x in &s.p.orders { if ui.selectable_label(x.id == now, &x.name).clicked() { app.orders.order = Some(x.id) } });
        if ui.button("New").clicked() { app.orders.order = fresh(app, s) }
        if ui.button("Rename...").clicked() { app.dialogs.rename = Some(Rename::Order(now, o.name.clone())) }
        if ui.button("Remove").clicked() { app.edit(s, "Remove an order of sections", |p| { p.orders.retain(|x| x.id != now); Ok(()) }); }
    });
    ui.add_space(8.0);
    let mut at = 0.0;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 6.0);
        for (i, n) in o.sections.iter().enumerate() {
            let x = all.iter().find(|x| x.name.eq_ignore_ascii_case(n));
            let long = x.map_or(0.0, |x| x.to - x.from);
            let on = playing.is_some_and(|b| b >= at && b < at + long);
            at += long;
            let r = ui.add(Button::new(RichText::new(n).color(if on { t.on_accent } else if x.is_none() { BAD } else { t.text })).fill(if on { t.accent } else { mix(t.accent, t.raised, 0.8) }));
            let r = if x.is_none() { r.on_hover_text("This section is gone") } else { r.on_hover_text("Click to move or remove it") };
            Popup::menu(&r).show(|ui| {
                if ui.add_enabled(i > 0, Button::new("Earlier")).clicked() { change(app, &|l| l.swap(i - 1, i)) }
                if ui.add_enabled(i + 1 < o.sections.len(), Button::new("Later")).clicked() { change(app, &|l| l.swap(i, i + 1)) }
                if ui.button("Once more").clicked() { change(app, &|l| l.insert(i, l[i].clone())) }
                if ui.button("Remove").clicked() { change(app, &|l| { l.remove(i); }) }
            });
        }
        if o.sections.is_empty() { ui.label(RichText::new("Nothing yet. Add sections below").color(t.dim)); }
    });
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Add").color(t.dim));
        for x in &all { if ui.button(&x.name).clicked() { change(app, &|l| l.push(x.name.clone())) } }
    });
    ui.add_space(6.0);
    let bars = at / s.p.beats_per_bar as f64;
    ui.label(RichText::new(format!("{} bars. Choose it under \"Play\" when you export.", kanade_studio::text::num(bars))).size(11.5).color(t.faint));
}

/// A new one with every section once.
fn fresh(app: &mut App, s: &Shown) -> Option<Id> {
    app.edit(s, "Add an order of sections", |p| {
        let name = (1..).map(|i| format!("Order {i}")).find(|n| !p.orders.iter().any(|o| o.name == *n)).unwrap_or_default();
        let list = p.sections().into_iter().map(|x| x.name).collect();
        Ok(p.add_order(&name, list))
    })
}
