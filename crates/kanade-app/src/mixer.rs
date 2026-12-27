//! Mixer strips, and the effects and sends of the chosen one.

use eframe::egui::*;
use kanade_core::{Band, Effect, EffectKind, Id, MASTER, Send, Shape as Curve, Side, Source, Track};
use kanade_engine::dsp::eq_response;
use rustfft::{FftPlanner, num_complex::Complex};

use crate::app::{Gift, App, Shown, Tab};
use crate::dialogs::Rename;
use crate::look::*;
use crate::sound;

/// The sound of the chosen mixer track right now, by pitch.
#[derive(Default)]
pub struct Spectrum {
    levels: Vec<f32>,
    track: Id,
}

const SIZE: usize = 4096;
const POINTS: usize = 180;
const LOW: f32 = 20.0;
const HIGH: f32 = 20000.0;

fn place(hz: f32) -> f32 {
    (hz / LOW).ln() / (HIGH / LOW).ln()
}
fn hz_at(x: f32) -> f32 {
    LOW * (HIGH / LOW).powf(x)
}

pub fn show(app: &mut App, ui: &mut Ui, rect: Rect, s: &Shown) {
    let t = th();
    ui.painter().rect_filled(rect, 0.0, t.panel);
    let body = Rect::from_min_max(rect.min + vec2(12.0, 10.0), rect.max - vec2(12.0, 10.0));
    let wide = (rect.width() * 0.36).clamp(400.0, 560.0);
    let strips = Rect::from_min_max(body.min, pos2(body.right() - wide - 10.0, body.bottom()));
    let panel = Rect::from_min_max(pos2(strips.right() + 10.0, body.top()), body.max);

    let mut inner = ui.new_child(UiBuilder::new().max_rect(strips).id_salt("strips"));
    inner.set_clip_rect(strips);
    // Tracks on trial stand after the others.
    let coming = app.sketch(s).map_or(vec![], |k| k.song.tracks.iter().filter(|t| s.p.track(t.id).is_err()).cloned().collect::<Vec<_>>());
    let whole = (s.p.tracks.len() + coming.len()) as f32 * 100.0 + 8.0 + 90.0;
    let v = app.view(s);
    if ui.rect_contains_pointer(strips) {
        let over_control = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| p.y > strips.top() + 26.0 && p.y < strips.bottom() - 24.0);
        let (d, middle) = ui.input(|i| (i.smooth_scroll_delta(), if i.pointer.middle_down() { i.pointer.delta().x } else { 0.0 }));
        // The wheel turns knobs and faders, so it only scrolls beside them.
        v.strips_left -= d.x + middle + if over_control { 0.0 } else { d.y };
    }
    v.strips_left = v.strips_left.clamp(0.0, (whole - strips.width()).max(0.0));
    let mut x = strips.left() - v.strips_left;
    for (i, m) in s.p.tracks.iter().enumerate() {
        let r = Rect::from_min_size(pos2(x, strips.top()), vec2(94.0, strips.height()));
        x += 100.0 + if i == 0 { 8.0 } else { 0.0 };
        if r.intersects(strips) { strip(app, &mut inner, r, m, s) }
    }
    for m in &coming {
        let r = Rect::from_min_size(pos2(x, strips.top()), vec2(94.0, strips.height()));
        x += 100.0;
        if !r.intersects(strips) { continue }
        let there = app.on(s, m.id);
        strip(app, &mut inner, r, m, &there);
        crate::ideas::dashed(inner.painter(), r.shrink(1.0), alpha(GOOD, 190));
    }
    if button(&inner, Rect::from_min_size(pos2(x, strips.top()), vec2(80.0, 30.0)), "add", "+ Shared", Kind::Ghost, 12.0).on_hover_text("A track that others can send sound to, for example one reverb for all of them").clicked() { sound::add_empty(app, s, "Shared", Source::Bus) }
    if button(&inner, Rect::from_min_size(pos2(x, strips.top() + 36.0), vec2(80.0, 30.0)), "weigh", "Balance...", Kind::Plain, 12.0).on_hover_text("Listens to every track on its own, then lets you say how loud and how near each should be beside the others").clicked() { crate::weigh::balance(app, s) }
    let (track, now) = { let v = app.view(s); (v.track, v.effect) };
    // Effects that are only proposed stand between the others, where they would be.
    let mut all = s.p.track(track).map_or(vec![], |m| m.effects.clone());
    let (mut only, mut tried, mut gone) = (vec![], vec![], vec![]);
    if let Some(k) = app.sketch(s) && s.p.track(track).is_ok() && let Ok(x) = k.song.track(track) {
        // Those that are set differently show how they are heard, and those that go are struck out.
        for e in &mut all {
            match x.effects.iter().find(|n| n.id == e.id) { Some(n) if n != e => { *e = n.clone(); tried.push(e.id) } Some(_) => {} None => gone.push(e.id) }
        }
        for (i, e) in x.effects.iter().enumerate().filter(|(_, e)| !s.p.effects().any(|o| o.id == e.id)) { all.insert(i.min(all.len()), e.clone()); only.push(e.id) }
    }
    let there = match now {
        Some(e) if only.contains(&e) => app.on(s, e),
        Some(e) if tried.contains(&e) => app.side(s, track, Side::Effect(e)),
        None => app.side(s, track, Side::Sends),
        _ => app.on(s, track),
    };
    let known = s.p.track(track).is_ok();
    let Ok(m) = there.p.track(track) else { return };
    let owner = Owner { id: m.id, name: m.name.clone(), color: if m.id == MASTER { t.accent } else { col(m.color) }, effects: if known { &all } else { &m.effects }, only: &only, tried: &tried, gone: &gone, known, track: Some(m) };
    let panel = crate::ideas::above(ui, panel, &there, match now { _ if !known => "", Some(_) => "This effect", None => "This" });
    effects(app, ui, panel, &owner, &there);
}

fn strip(app: &mut App, ui: &mut Ui, r: Rect, m: &Track, s: &Shown) {
    let t = th();
    let here = app.view(s).track == m.id;
    let c = if m.id == MASTER { Color32::from_rgb(214, 212, 208) } else { col(m.color) };
    let whole = ui.interact(r, ui.scope_id().with(("strip", m.id)), Sense::click());
    let p = ui.painter().clone();
    let hot = if whole.hovered() { 4 } else { 0 };
    plate(&p, r, 9.0, lift(t.raised, hot), lift(t.raised, -5 + hot), Some(if here { mix(c, t.bg, 0.35) } else { lift(t.line, -4) }));
    flat(&p, Rect::from_min_size(r.min + vec2(10.0, 8.0), vec2(r.width() - 20.0, 3.0)), 1.5, c);
    label(&p, &m.name, pos2(r.center().x, r.top() + 23.0), Align2::CENTER_CENTER, 12.0, true, if m.mute { t.faint } else { t.text }, r.width() - 12.0);
    if whole.clicked() || whole.secondary_clicked() { app.choose(s, m.id) }
    if whole.double_clicked() { app.dialogs.rename = Some(Rename::Track(m.id, m.name.clone())) }
    whole.context_menu(|ui| {
        if ui.button("Rename...").clicked() { app.dialogs.rename = Some(Rename::Track(m.id, m.name.clone())); ui.close(); }
        if !m.is_bus() { crate::layers::menu(app, ui, s, m) }
        if m.id != MASTER { crate::timeline::copy_menu(app, ui, s, m) }
        if m.id != MASTER && ui.button("Remove").clicked() { app.edit(s, "Remove a track", |p| p.remove_track(m.id)); ui.close(); }
    });
    if whole.dnd_hover_payload::<Gift>().is_some_and(|g| matches!(*g, Gift::Effect(..))) { p.rect_stroke(r, 9.0, Stroke::new(2.0, t.accent), StrokeKind::Inside); }
    if let Some(g) = whole.dnd_release_payload::<Gift>() {
        match &*g {
            Gift::Effect(name, kind) => add_effect(app, s, m.id, name, kind.clone()),
            _ => app.toast("Only effects go here. Drop instruments and sounds on the song above", true),
        }
    }
    // On trial these may stand elsewhere.
    let (level, side) = (app.side(s, m.id, Side::Level), app.side(s, m.id, Side::Pan));
    let mute = if m.id == MASTER { m.mute } else { app.side(s, m.id, Side::Mute).p.track(m.id).map_or(m.mute, |t| t.mute) };
    let mut pan = side.p.track(m.id).map_or(m.pan, |t| t.pan);
    if knob(ui, ("pan", m.id), pos2(r.center().x, r.top() + 51.0), 14.5, &mut pan, &PAN, c).changed() {
        app.drag(&side, &format!("pan {}", m.id), "Pan a track", |p| { p.track_mut(m.id)?.pan = pan; Ok(()) });
    }
    let track = Rect::from_min_max(pos2(r.left() + 12.0, r.top() + 82.0), pos2(r.left() + 48.0, r.bottom() - 46.0));
    let mut db = level.p.track(m.id).map_or(m.gain_db, |t| t.gain_db).max(-60.0);
    if track.height() > 20.0 {
        if fader(ui, ("gain", m.id), track, &mut db, c).changed() {
            app.drag(&level, &format!("gain {}", m.id), &format!("Set the level of {}", m.name), |p| { p.set_level(m.id, db) });
        }
        let l = app.levels.get(&m.id).copied().unwrap_or_default();
        meter(&p, Rect::from_min_max(pos2(r.left() + 60.0, track.top()), pos2(r.left() + 72.0, track.bottom())), l.now, l.hold);
    }
    let y = r.bottom() - 38.0;
    label(&p, write_db(db), pos2(r.center().x, y + 28.0), Align2::CENTER_CENTER, 11.0, false, t.dim, 80.0);
    if switch(ui, Rect::from_min_size(pos2(r.center().x - 24.0, y), vec2(22.0, 17.0)), ("m", m.id), "M", mute, if mute != m.mute { WARM } else { t.accent }).clicked() {
        app.mute(s, m.id);
    }
    if m.id != MASTER && switch(ui, Rect::from_min_size(pos2(r.center().x + 2.0, y), vec2(22.0, 17.0)), ("s", m.id), "S", m.solo, WARM).clicked() {
        app.solo(s, m.id);
    }
}

/// Puts an effect on a track, or on a single recording, and shows it.
pub fn add_effect(app: &mut App, s: &Shown, owner: Id, name: &str, kind: EffectKind) {
    let Some(id) = app.edit(s, &format!("Add {name}"), |p| p.add_effect(owner, kind, None)) else { return };
    match s.p.clip(owner) {
        Ok(c) => {
            app.choose(s, c.track);
            let v = app.view(s);
            (v.piece, v.piece_effect, v.tab) = (Some(owner), Some(id), Some(Tab::Sound));
        }
        Err(_) => {
            app.choose(s, owner);
            let v = app.view(s);
            (v.effect, v.tab) = (Some(id), Some(Tab::Mixer));
        }
    }
}

/// Whose effects are shown: a track, or one recording on a track.
pub struct Owner<'a> {
    pub id: Id,
    pub name: String,
    pub color: Color32,
    pub effects: &'a [Effect],
    /// Those that are only proposed.
    pub only: &'a [Id],
    /// Those that an idea sets differently, and those that it takes away.
    pub tried: &'a [Id],
    pub gone: &'a [Id],
    /// The track is in the song itself.
    pub known: bool,
    pub track: Option<&'a Track>,
}

impl Owner<'_> {
    fn chosen<'v>(&self, v: &'v mut crate::app::View) -> &'v mut Option<Id> {
        if self.track.is_some() { &mut v.effect } else { &mut v.piece_effect }
    }
}

pub const BUILT_IN: [(&str, &str); 8] = [("eq", "EQ"), ("compressor", "Compressor"), ("limiter", "Limiter"), ("reverb", "Reverb"), ("delay", "Delay"), ("saturator", "Saturator"), ("chorus", "Chorus"), ("stereo", "Stereo width")];

pub fn effects(app: &mut App, ui: &mut Ui, r: Rect, m: &Owner, s: &Shown) {
    let t = th();
    let p = ui.painter().clone();
    plate(&p, r, 9.0, t.raised, lift(t.raised, -5), Some(lift(t.line, -4)));
    let c = m.color;
    let name = label(&p, &m.name, r.min + vec2(16.0, 20.0), Align2::LEFT_CENTER, 13.0, true, t.text, 110.0);
    let mut at = name.right() + 14.0;
    let now = m.chosen(app.view(s));
    if now.is_some_and(|e| !m.effects.iter().any(|x| x.id == e)) || (m.track.is_none() && now.is_none()) { *now = m.effects.first().map(|e| e.id) }
    let now = *now;
    // Chips for each effect in the order the sound passes them, then the sends.
    let chips = Rect::from_min_max(pos2(at, r.top() + 8.0), pos2(r.right() - 12.0, r.top() + 32.0));
    let room = chips.width() - 112.0;
    let each = (room / m.effects.len().max(1) as f32).clamp(24.0, 96.0);
    for (i, e) in m.effects.iter().enumerate() {
        let q = Rect::from_min_size(pos2(at, chips.top()), vec2(each - 5.0, 24.0));
        at += each;
        let b = button(ui, q, ("fx", e.id), e.kind.name(), if now == Some(e.id) { Kind::On } else { Kind::Plain }, 11.5);
        if m.only.contains(&e.id) || m.tried.contains(&e.id) { crate::ideas::dashed(&p, q, GOOD) }
        if m.gone.contains(&e.id) { crate::ideas::struck(&p, q) }
        if !e.enabled { p.hline(q.shrink(6.0).x_range(), q.center().y, Stroke::new(1.2, t.dim)) ; }
        if b.clicked() { *m.chosen(app.view(s)) = Some(e.id) }
        // Its place among those of the song itself.
        let i = i - m.effects[..i].iter().filter(|x| m.only.contains(&x.id)).count();
        let last = i + 1 + m.only.len() >= m.effects.len();
        if (s.idea.is_none() || !m.known) && ![m.only, m.tried, m.gone].iter().any(|l| l.contains(&e.id)) { b.context_menu(|ui| {
            if ui.button(if e.enabled { "Switch off" } else { "Switch on" }).clicked() { app.edit(s, "Switch an effect", |p| { let x = p.effect_mut(e.id)?; x.enabled = !x.enabled; Ok(()) }); ui.close(); }
            for (text, to, ok) in [("Earlier", i.wrapping_sub(1), i > 0), ("Later", i + 1, !last)] {
                if ok && ui.button(text).clicked() { app.edit(s, "Move an effect", |p| { p.chain_mut(m.id)?.swap(i, to); Ok(()) }); ui.close(); }
            }
            if ui.button("Remove").clicked() { remove(app, s, e.id); ui.close(); }
        }); }
    }
    let plus = button(ui, Rect::from_min_size(pos2(at, chips.top()), vec2(26.0, 24.0)), "add fx", "+", Kind::Plain, 15.0).on_hover_text("Add an effect");
    let mut add = None;
    Popup::menu(&plus).width(200.0).show(|ui| {
        for (id, name) in BUILT_IN {
            if ui.button(name).clicked() { add = EffectKind::preset(id) }
        }
        ui.separator();
        ui.menu_button("Plugins", |ui| ScrollArea::vertical().max_height(380.0).show(ui, |ui| for x in app.browser.plugins().iter().filter(|x| x.instrument != Some(true)) {
            if ui.button(&x.name).clicked() { add = Some(EffectKind::Plugin(x.plugin())) }
        }));
    });
    if let Some(kind) = add {
        let label = format!("Add {}", kind.name());
        if let Some(id) = app.edit(s, &label, |p| p.add_effect(m.id, kind, None)) { *m.chosen(app.view(s)) = Some(id) }
    }
    if m.track.is_some_and(|t| t.id != MASTER) {
        let q = Rect::from_min_size(pos2(r.right() - 76.0, chips.top()), vec2(64.0, 24.0));
        if button(ui, q, "sends", "Sends", if now.is_none() { Kind::On } else { Kind::Plain }, 11.5).clicked() { app.view(s).effect = None }
    }
    let body = Rect::from_min_max(r.min + vec2(14.0, 40.0), r.max - vec2(14.0, 12.0));
    match m.effects.iter().find(|e| Some(e.id) == now) {
        Some(e) => effect(app, ui, body, e, m, c, s),
        None if m.track.is_none() => {
            label(&p, "Add an effect with +. It changes only this recording", body.center(), Align2::CENTER_CENTER, 13.0, false, t.dim, body.width());
        }
        None if m.id == MASTER => {
            label(&p, "Add an EQ, compressor or limiter here to master the song", body.center(), Align2::CENTER_CENTER, 13.0, false, t.dim, body.width());
        }
        None => if let Some(m) = m.track { sends(app, ui, body, m, s) },
    }
}

fn remove(app: &mut App, s: &Shown, effect: Id) {
    app.edit(s, "Remove an effect", |p| p.remove_effect(effect));
}

fn sends(app: &mut App, ui: &mut Ui, r: Rect, m: &Track, s: &Shown) {
    let t = th();
    ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_size(r.min, vec2(r.width(), 28.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.label(RichText::new("Plays into").color(t.dim));
        let out = m.output.and_then(|o| s.p.track(o).ok()).map_or("Nothing", |o| o.name.as_str());
        ComboBox::from_id_salt("out").selected_text(out).show_ui(ui, |ui| for o in s.p.tracks.iter().filter(|o| o.is_bus() && o.id != m.id && !s.p.would_loop(m.id, o.id)) {
            if ui.selectable_label(m.output == Some(o.id), &o.name).clicked() { app.edit(s, "Change where a track plays", |p| { p.track_mut(m.id)?.output = Some(o.id); Ok(()) }); }
        });
        ui.label(RichText::new("and sends a part to:").color(t.dim));
    });
    let targets: Vec<&Track> = s.p.tracks.iter().filter(|o| o.is_bus() && o.id != m.id && o.id != MASTER && Some(o.id) != m.output && !s.p.would_loop(m.id, o.id)).collect();
    if targets.is_empty() {
        label(ui.painter(), "Add a shared track first (+ Shared), for example with a reverb on it", r.center(), Align2::CENTER_CENTER, 13.0, false, t.dim, r.width());
    }
    let range = Range::new(-60.0, 6.0, -60.0, write_db);
    let range = Range { log: false, ..range };
    let across = (r.width() / 80.0).floor().max(1.0) as usize;
    for (i, o) in targets.iter().enumerate() {
        let cell = Rect::from_min_size(r.min + vec2((i % across) as f32 * 80.0, 36.0 + (i / across) as f32 * 88.0), vec2(74.0, 84.0));
        if cell.bottom() > r.bottom() + 8.0 { break; }
        let mut db = m.sends.iter().find(|x| x.to == o.id).map_or(-60.0, |x| x.gain_db.max(-60.0));
        if named_knob(ui, ("send", m.id, o.id), cell, &o.name, &mut db, &range, col(o.color)).changed() {
            app.drag(s, &format!("send {} {}", m.id, o.id), "Change a send", |p| {
                let list = &mut p.track_mut(m.id)?.sends;
                list.retain(|x| x.to != o.id);
                if db > -59.9 { list.push(Send { to: o.id, gain_db: db }) }
                Ok(())
            });
        }
    }
}

type Knob<'a> = (&'a str, &'a mut f32, Range);

pub fn patch_knobs(x: &mut kanade_core::Patch) -> Vec<Knob<'_>> {
    x.knobs.iter_mut().map(|k| { let r = Range::new(k.low, k.high, k.value, write_plain); (k.name.as_str(), &mut k.value, r) }).collect()
}

/// The knobs of each built-in effect.
fn knobs(kind: &mut EffectKind) -> Vec<Knob<'_>> {
    fn ratio(v: f32) -> String { format!("{v:.1} : 1") }
    fn beats(v: f32) -> String { format!("{v:.2} beats") }
    match kind {
        EffectKind::Eq { .. } | EffectKind::Plugin(_) => vec![],
        EffectKind::Patch(x) => patch_knobs(x),
        EffectKind::Compressor { threshold_db, ratio: x, attack_ms, release_ms, knee_db, makeup_db } => vec![
            ("Threshold", threshold_db, Range::new(-60.0, 0.0, -18.0, write_db)),
            ("Ratio", x, Range::log(1.0, 20.0, 3.0, ratio)),
            ("Attack", attack_ms, Range::log(0.1, 200.0, 15.0, write_ms)),
            ("Release", release_ms, Range::log(10.0, 1500.0, 150.0, write_ms)),
            ("Knee", knee_db, Range::new(0.0, 24.0, 6.0, write_db)),
            ("Make-up", makeup_db, Range::new(-12.0, 24.0, 0.0, write_db)),
        ],
        EffectKind::Limiter { gain_db, ceiling_db, release_ms } => vec![("Push", gain_db, Range::new(0.0, 24.0, 0.0, write_db)), ("Ceiling", ceiling_db, Range::new(-12.0, 0.0, -1.0, write_db)), ("Release", release_ms, Range::log(10.0, 1000.0, 120.0, write_ms))],
        EffectKind::Reverb { size, damping, predelay_ms, low_cut_hz, width } => vec![
            ("Length", size, Range::log(0.2, 15.0, 2.2, write_seconds)),
            ("Damping", damping, Range::new(0.0, 1.0, 0.45, write_part)),
            ("Pre-delay", predelay_ms, Range::new(0.0, 200.0, 20.0, write_ms)),
            ("Low cut", low_cut_hz, Range::log(20.0, 1000.0, 180.0, write_hz)),
            ("Width", width, Range::new(0.0, 1.0, 1.0, write_part)),
        ],
        EffectKind::Delay { beats: b, feedback, high_cut_hz, .. } => vec![("Time", b, Range::log(0.0625, 4.0, 0.75, beats)), ("Feedback", feedback, Range::new(0.0, 0.95, 0.35, write_part)), ("High cut", high_cut_hz, Range::log(500.0, 20000.0, 6000.0, write_hz))],
        EffectKind::Saturator { drive_db } => vec![("Drive", drive_db, Range::new(0.0, 36.0, 6.0, write_db))],
        EffectKind::Chorus { rate_hz, depth } => vec![("Speed", rate_hz, Range::log(0.05, 8.0, 0.6, write_plain)), ("Depth", depth, Range::new(0.0, 1.0, 0.4, write_part))],
        EffectKind::Stereo { width, mono_below_hz } => vec![("Width", width, Range::new(0.0, 2.0, 1.0, write_part)), ("Mono below", mono_below_hz, Range::log(10.0, 500.0, 120.0, write_hz))],
    }
}

fn effect(app: &mut App, ui: &mut Ui, r: Rect, e: &Effect, m: &Owner, c: Color32, s: &Shown) {
    let t = th();
    // On, how much, and away with it: the same place for every effect.
    let foot = Rect::from_min_max(pos2(r.left(), r.bottom() - 26.0), r.max);
    let p = ui.painter().clone();
    if switch(ui, Rect::from_min_size(foot.min + vec2(0.0, 3.0), vec2(40.0, 20.0)), ("on", e.id), if e.enabled { "On" } else { "Off" }, e.enabled, c).clicked() {
        app.edit(s, "Switch an effect", |p| { let x = p.effect_mut(e.id)?; x.enabled = !x.enabled; Ok(()) });
    }
    let mut amount = e.mix;
    label(&p, "Mix", foot.min + vec2(56.0, 13.0), Align2::LEFT_CENTER, 11.0, false, t.dim, 40.0);
    ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_size(foot.min + vec2(82.0, 1.0), vec2(190.0, 24.0))), |ui| {
        ui.spacing_mut().slider_width = 110.0;
        if ui.add(Slider::new(&mut amount, 0.0..=1.0).custom_formatter(|v, _| format!("{:.0} %", v * 100.0)).custom_parser(|x| x.trim_end_matches('%').trim().parse::<f64>().ok().map(|v| v / 100.0))).changed() {
            app.drag(s, &format!("mix {}", e.id), "Change how much of an effect is heard", |p| { p.effect_mut(e.id)?.mix = amount; Ok(()) });
        }
    });
    if button(ui, Rect::from_min_size(pos2(foot.right() - 66.0, foot.top() + 2.0), vec2(66.0, 22.0)), "remove", "Remove", Kind::Ghost, 11.5).clicked() { remove(app, s, e.id) }
    let body = Rect::from_min_max(r.min, pos2(r.right(), foot.top() - 8.0));
    match &*e.kind {
        EffectKind::Eq { bands } => return equalizer(app, ui, body, e.id, bands, m, c, s),
        EffectKind::Plugin(x) => return plugin_panel(app, ui, body, e.id, &x.name, false, s),
        _ => {}
    }
    let mut kind = (*e.kind).clone();
    let mut changed = false;
    let list = knobs(&mut kind);
    let side = if matches!(*e.kind, EffectKind::Compressor { .. } | EffectKind::Limiter { .. }) { 26.0 } else { 0.0 };
    let across = (((body.width() - side) / 76.0).floor().max(1.0) as usize).min(6);
    for (i, (name, value, range)) in list.into_iter().enumerate() {
        let cell = Rect::from_min_size(body.min + vec2((i % across) as f32 * 78.0, (i / across) as f32 * 88.0), vec2(74.0, 84.0));
        changed |= named_knob(ui, ("fx", e.id, i), cell, name, value, &range, c).changed();
    }
    if let EffectKind::Patch(_) = &*e.kind && button(ui, Rect::from_min_size(pos2(foot.right() - 150.0, foot.top() + 2.0), vec2(78.0, 22.0)), "patch", "Nodes...", Kind::Ghost, 11.5).on_hover_text("See and change how it is made").clicked() { crate::nodes::open(app, s, e.id) }
    if let EffectKind::Delay { ping_pong, .. } = &mut kind {
        ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_size(body.min + vec2(244.0, 28.0), vec2(150.0, 26.0))), |ui| changed |= ui.checkbox(ping_pong, "Left and right").changed());
    }
    if changed {
        app.drag(s, &format!("effect {}", e.id), &format!("Change {}", e.kind.name()), |p| { p.effect_mut(e.id)?.kind = kind.into(); Ok(()) });
    }
    if side > 0.0 {
        // How far the level is held down at this moment.
        let bar = Rect::from_min_max(pos2(body.right() - 14.0, body.top() + 4.0), pos2(body.right() - 4.0, body.bottom() - 14.0));
        let db = s.status.units.iter().find(|u| u.0 == e.id).and_then(|u| Some(s.live.shared()?.reduction(u.1))).unwrap_or(0.0).abs();
        flat(&p, bar, 2.0, t.well);
        p.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width(), bar.height() * (db / 24.0).min(1.0))), 2.0, WARM);
        label(&p, format!("-{db:.0}"), pos2(bar.center().x, body.bottom() - 4.0), Align2::CENTER_CENTER, 10.0, false, t.dim, 30.0);
    }
}

/// The plugin's own interface as a part of Kanade's window.
fn embed(app: &mut App, ui: &mut Ui, r: Rect, owner: Id, name: &str, x: &std::sync::Arc<kanade_plugins::Remote>, s: &Shown) {
    let t = th();
    let p = ui.painter().clone();
    let y = r.top() + 11.0;
    let hint = if name.contains("Omnisphere") { "If you see a large picture, click it to go on" } else { "Turn its knobs here; the song remembers them" };
    label(&p, hint, pos2(r.left() + 2.0, y), Align2::LEFT_CENTER, 11.5, false, t.dim, (r.width() - 130.0).max(1.0));
    if button(ui, Rect::from_min_size(pos2(r.right() - 116.0, r.top()), vec2(116.0, 22.0)), ("own", owner), "Own window", Kind::Plain, 11.5).clicked() {
        let (title, x) = (format!("{name} - {}", s.p.name), x.clone());
        app.work("Opening the window", move || x.show(&title), |_, _| ());
        return;
    }
    let body = Rect::from_min_max(pos2(r.left(), r.top() + 28.0), r.max);
    p.rect_filled(body, 4.0, t.well);
    if let Some(e) = x.trouble() {
        label(&p, format!("{e}. Try \"Own window\""), body.center(), Align2::CENTER_CENTER, 12.5, false, WARM, body.width());
        return;
    }
    let dots = ui.ctx().pixels_per_point();
    let size = x.size().unwrap_or((0, 0));
    if size.0 == 0 { label(&p, "Loading its interface...", body.center(), Align2::CENTER_CENTER, 12.5, false, t.dim, body.width()); }
    let whole = vec2(size.0 as f32, size.1 as f32) / dots;
    let mut inner = ui.new_child(UiBuilder::new().max_rect(body).id_salt(("embed", owner)));
    inner.spacing_mut().scroll = style::ScrollStyle::solid();
    let out = ScrollArea::both().auto_shrink(false).id_salt("plugin").show(&mut inner, |ui| { ui.allocate_space(whole); });
    let seen = out.inner_rect;
    // Only as large as the interface, in the middle of the room there is.
    let shown = Rect::from_center_size(seen.center(), if size.0 == 0 { seen.size() } else { whole.min(seen.size()) });
    let px = |v: f32| (v * dots).round() as i32;
    app.embedded = Some(crate::embed::Target {
        remote: x.clone(),
        window: ui.ctx().viewport_id(),
        area: [px(shown.left()), px(shown.top()), px(shown.width()), px(shown.height())],
        scroll: [px(out.state.clamped_offset().x), px(out.state.clamped_offset().y)],
    });
    if size.0 == 0 { ui.ctx().request_repaint_after(std::time::Duration::from_millis(80)) }
}

/// `inside`: shows the interface here rather than only a button for its window.
pub fn plugin_panel(app: &mut App, ui: &mut Ui, r: Rect, owner: Id, name: &str, inside: bool, s: &Shown) {
    let t = th();
    let c = r.center();
    let remote = s.live.plugins.get(owner);
    let alive = remote.as_ref().is_some_and(|x| x.is_alive());
    let of = s.p.tracks.iter().find(|t| t.id == owner || t.effects.iter().any(|e| e.id == owner)).or_else(|| s.p.clips.iter().find(|c| c.effects().iter().any(|e| e.id == owner)).and_then(|c| s.p.track(c.track).ok()));
    if let Some(k) = of.filter(|t| remote.is_none() && s.status.resting.contains(&t.id)) {
        label(ui.painter(), format!("{name} is resting"), c - vec2(0.0, 34.0), Align2::CENTER_CENTER, 17.0, true, t.text, r.width());
        label(ui.painter(), "The kept sound of this track plays instead", c - vec2(0.0, 13.0), Align2::CENTER_CENTER, 11.5, false, t.dim, r.width());
        if button(ui, Rect::from_center_size(c + vec2(0.0, 18.0), vec2(150.0, 32.0)), ("wake", owner), "Load it to change it", Kind::Accent, 13.0).clicked() { s.live.wake(k.id) }
        return;
    }
    let p = ui.painter().clone();
    if let Some(x) = remote.as_ref().filter(|x| inside && alive && !x.window_open() && r.height() > 120.0) { return embed(app, ui, r, owner, name, x, s) }
    label(&p, name, c - vec2(0.0, 34.0), Align2::CENTER_CENTER, 17.0, true, t.text, r.width());
    let about = match &remote {
        Some(x) if alive => format!("{} {}", x.info.vendor, x.info.version),
        Some(_) => "It has stopped working. The rest of the song goes on".into(),
        None if s.status.problems.iter().any(|x| x.contains(name)) => "It could not be loaded".into(),
        None => "Loading...".into(),
    };
    label(&p, about, c - vec2(0.0, 13.0), Align2::CENTER_CENTER, 11.5, false, if remote.is_some() && !alive { WARM } else { t.dim }, r.width());
    let b = Rect::from_center_size(c + vec2(0.0, 18.0), vec2(150.0, 32.0));
    match remote {
        Some(x) if alive => {
            let open = x.window_open();
            if button(ui, b, ("window", owner), if open { "Close window" } else { "Open window" }, if open { Kind::Plain } else { Kind::Accent }, 13.0).clicked() {
                let title = format!("{name} - {}", s.p.name);
                app.work("Opening the window", move || if open { x.hide() } else { x.show(&title) }, |_, _| ());
            }
            if inside && open {
                label(&p, "Close its window to see it here", c + vec2(0.0, 52.0), Align2::CENTER_CENTER, 12.0, false, t.dim, r.width());
            }
        }
        _ => {
            if button(ui, b, ("again", owner), "Start again", Kind::Plain, 13.0).clicked() { s.live.reopen(owner) }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn equalizer(app: &mut App, ui: &mut Ui, r: Rect, id: Id, bands: &[Band], m: &Owner, c: Color32, s: &Shown) {
    let t = th();
    let g = Rect::from_min_max(r.min, pos2(r.right(), r.bottom() - 30.0));
    let p = ui.painter().with_clip_rect(g);
    plate(&p, g, 7.0, t.well, t.well, Some(lift(t.line, -14)));
    const SPAN: f32 = 18.0;
    let x = |hz: f32| g.left() + place(hz) * g.width();
    let y = |db: f32| g.center().y - db / SPAN * (g.height() / 2.0 - 8.0);
    for hz in [50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0] {
        p.vline(x(hz), g.y_range(), Stroke::new(1.0, Color32::from_white_alpha(9)));
        label(&p, if hz >= 1000.0 { format!("{:.0}k", hz / 1000.0) } else { format!("{hz:.0}") }, pos2(x(hz) + 4.0, g.bottom() - 9.0), Align2::LEFT_CENTER, 9.5, false, t.faint, 40.0);
    }
    for db in [-12.0, -6.0, 0.0, 6.0, 12.0] {
        p.hline(g.x_range(), y(db), Stroke::new(1.0, Color32::from_white_alpha(if db == 0.0 { 26 } else { 9 })));
        if db != 0.0 { label(&p, format!("{db:+.0}"), pos2(g.right() - 5.0, y(db)), Align2::RIGHT_CENTER, 9.5, false, t.faint, 30.0); }
    }
    spectrum(app, m.id, s);
    let mut mesh = Mesh::default();
    let soft = |i: usize| app.spectrum.levels.get(i).copied().unwrap_or(0.0);
    for i in 0..POINTS {
        let q = pos2(g.left() + 1.0 + (g.width() - 2.0) * i as f32 / (POINTS - 1) as f32, g.bottom() - 1.0);
        mesh.colored_vertex(q - vec2(0.0, soft(i) * (g.height() - 10.0)), alpha(c, 74));
        mesh.colored_vertex(q, alpha(c, 14));
        if i > 0 { let n = i as u32 * 2; mesh.add_triangle(n - 2, n - 1, n); mesh.add_triangle(n - 1, n + 1, n); }
    }
    p.add(Shape::mesh(mesh));
    let n = (g.width() / 2.0) as usize;
    let curve: Vec<Pos2> = (0..=n).map(|i| { let f = i as f32 / n as f32; pos2(g.left() + f * g.width(), y(eq_response(bands, hz_at(f), 48000.0)).clamp(g.top() - 4.0, g.bottom() + 4.0)) }).collect();
    p.line(curve, Stroke::new(2.2, c));

    let key = ui.scope_id().with(("band", id));
    let mut now: usize = ui.data(|d| d.get_temp(key)).unwrap_or(0).min(bands.len().saturating_sub(1));
    let mut new = bands.to_vec();
    let mut changed = false;
    let back = ui.interact(g, ui.scope_id().with(("graph", id)), Sense::click()).on_hover_text_at_pointer("Double-click to add a band. Drag points, wheel for width, right-click to remove");
    if let (true, Some(at), true) = (back.double_clicked(), back.interact_pointer_pos(), new.len() < 8) {
        let db = -(at.y - g.center().y) / (g.height() / 2.0 - 8.0) * SPAN;
        now = new.len();
        new.push(Band { shape: Curve::Bell, hz: hz_at((at.x - g.left()) / g.width()), gain_db: db.clamp(-SPAN, SPAN), q: 1.0 });
        changed = true;
    }
    let mut gone = None;
    for (i, b) in bands.iter().enumerate() {
        let cut = matches!(b.shape, Curve::LowCut | Curve::HighCut);
        let q = pos2(x(b.hz), y(if cut { 0.0 } else { b.gain_db }));
        let h = ui.interact(Rect::from_center_size(q, Vec2::splat(20.0)), ui.scope_id().with(("point", id, i)), Sense::click_and_drag()).on_hover_and_drag_cursor(CursorIcon::Grab);
        if h.is_pointer_button_down_on() { now = i }
        if h.dragged_by(PointerButton::Primary)
            && let Some(at) = h.interact_pointer_pos() {
                new[i].hz = hz_at(((at.x - g.left()) / g.width()).clamp(0.0, 1.0));
                if !cut { new[i].gain_db = (-(at.y - g.center().y) / (g.height() / 2.0 - 8.0) * SPAN).clamp(-SPAN, SPAN) }
                changed = true;
            }
        if h.hovered() {
            let turn = wheel(ui).y;
            if turn != 0.0 { new[i].q = (new[i].q * 1.12f32.powf(turn.signum())).clamp(0.1, 12.0); now = i; changed = true; }
        }
        if h.secondary_clicked() { gone = Some(i) }
        let here = now == i;
        dot(&p, q, if here { 10.0 } else { 8.0 }, alpha(c, if here || h.hovered() { 95 } else { 45 }));
        plate(&p, Rect::from_center_size(q, Vec2::splat(12.0)), 6.0, mix(c, Color32::WHITE, 0.72), mix(c, Color32::WHITE, 0.5), Some(c));
        label(&p, format!("{}", i + 1), q, Align2::CENTER_CENTER, 8.5, true, t.on_accent, 20.0);
    }
    if let Some(i) = gone { new.remove(i); changed = true; }
    ui.data_mut(|d| d.insert_temp(key, now));
    let line = Rect::from_min_max(pos2(r.left(), g.bottom() + 5.0), r.max);
    ui.scope_builder(UiBuilder::new().max_rect(line).layout(Layout::left_to_right(Align::Center)), |ui| {
        let Some(b) = new.get_mut(now) else { return };
        ui.spacing_mut().item_spacing.x = 6.0;
        let names = [(Curve::Bell, "Bell"), (Curve::LowShelf, "Low shelf"), (Curve::HighShelf, "High shelf"), (Curve::LowCut, "Low cut"), (Curve::HighCut, "High cut")];
        ui.label(RichText::new(format!("Band {}", now + 1)).color(t.dim).size(12.0));
        ComboBox::from_id_salt("shape").width(92.0).selected_text(names.iter().find(|n| n.0 == b.shape).map_or("", |n| n.1)).show_ui(ui, |ui| for (k, n) in names { changed |= ui.selectable_value(&mut b.shape, k, n).changed() });
        let speed = b.hz * 0.005;
        changed |= ui.add(DragValue::new(&mut b.hz).range(LOW..=HIGH).speed(speed).max_decimals(0).suffix(" Hz")).changed();
        if !matches!(b.shape, Curve::LowCut | Curve::HighCut) { changed |= ui.add(DragValue::new(&mut b.gain_db).range(-24.0..=24.0).speed(0.05).max_decimals(1).suffix(" dB")).changed(); }
        changed |= ui.add(DragValue::new(&mut b.q).range(0.1..=12.0).speed(0.01).max_decimals(2).prefix("Q ")).changed();
    });
    if changed {
        app.drag(s, &format!("effect {id}"), "Change an EQ", |p| { p.effect_mut(id)?.kind = EffectKind::Eq { bands: new }.into(); Ok(()) });
    }
}

/// Follows the chosen track's sound: quick to rise, slow to fall.
fn spectrum(app: &mut App, track: Id, s: &Shown) {
    let Some(shared) = s.live.shared() else { return };
    let slot = s.status.meters.iter().find(|m| m.0 == track).map_or(usize::MAX, |m| m.1);
    shared.watch.store(slot, std::sync::atomic::Ordering::Relaxed);
    let x = &mut app.spectrum;
    if x.track != track { (x.track, x.levels) = (track, vec![0.0; POINTS]) }
    x.levels.resize(POINTS, 0.0);
    let quiet = !s.status.playing && x.levels.iter().all(|l| *l < 0.005);
    let sound = shared.scope(SIZE);
    if quiet && sound.iter().all(|v| v[0].abs() + v[1].abs() < 1e-5) { return }
    let mut data: Vec<Complex<f32>> = sound.iter().enumerate().map(|(i, v)| { let w = 0.5 - 0.5 * (i as f32 * std::f32::consts::TAU / SIZE as f32).cos(); Complex::new((v[0] + v[1]) * 0.5 * w, 0.0) }).collect();
    FftPlanner::new().plan_fft_forward(SIZE).process(&mut data);
    let rate = s.status.rate.max(8000) as f32;
    for i in 0..POINTS {
        let (a, b) = (hz_at((i as f32 - 0.5) / (POINTS - 1) as f32), hz_at((i as f32 + 0.5) / (POINTS - 1) as f32));
        let (a, b) = (a * SIZE as f32 / rate, b * SIZE as f32 / rate);
        // Below a few hundred hertz there are fewer readings than points, so they are joined smoothly.
        let power = if b - a < 1.0 {
            let k = ((a + b) / 2.0).max(1.0);
            let (f, k) = (k.fract(), k as usize);
            data[k].norm() * (1.0 - f) + data[k + 1].norm() * f
        } else {
            data[a as usize..(b as usize + 1).min(SIZE / 2)].iter().map(|v| v.norm()).fold(0.0, f32::max)
        };
        let tilt = (i as f32 / POINTS as f32 - 0.5) * 24.0;
        let level = ((kanade_engine::db(power * 4.0 / SIZE as f32) + tilt + 78.0) / 78.0).clamp(0.0, 1.0);
        let l = &mut x.levels[i];
        *l = if level > *l { *l + (level - *l) * 0.55 } else { *l + (level - *l) * 0.10 };
    }
    app.ctx.request_repaint_after(std::time::Duration::from_millis(16));
}
