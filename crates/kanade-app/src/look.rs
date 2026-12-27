//! Colours, type and the hand-drawn controls everything in the window is made of.

use std::cell::Cell;
use std::sync::Arc;

use eframe::egui::epaint::{Mesh, Shadow, text::{FontTweak, TextWrapping, VariationCoords}};
use eframe::egui::text::LayoutJob;
use eframe::egui::*;
use kanade_core::Color;

#[derive(Clone, Copy)]
pub struct Theme {
    pub name: &'static str,
    pub bg: Color32,
    pub panel: Color32,
    pub raised: Color32,
    /// Sunken areas: fields, graphs, tracks of faders.
    pub well: Color32,
    pub line: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}
pub const GOOD: Color32 = rgb(112, 192, 130);
pub const WARM: Color32 = rgb(232, 190, 92);
pub const BAD: Color32 = rgb(222, 92, 88);

pub const THEMES: [Theme; 3] = [
    Theme { name: "Dark studio", bg: rgb(20, 20, 23), panel: rgb(28, 28, 32), raised: rgb(38, 38, 43), well: rgb(18, 18, 21), line: rgb(56, 56, 61), text: rgb(228, 226, 222), dim: rgb(156, 154, 152), faint: rgb(112, 111, 112), accent: rgb(236, 138, 88), on_accent: rgb(38, 20, 12) },
    Theme { name: "Night sea", bg: rgb(15, 20, 27), panel: rgb(22, 29, 38), raised: rgb(32, 41, 52), well: rgb(12, 16, 22), line: rgb(48, 60, 74), text: rgb(222, 229, 236), dim: rgb(146, 160, 174), faint: rgb(102, 116, 130), accent: rgb(98, 178, 214), on_accent: rgb(8, 26, 36) },
    Theme { name: "Plum blossom", bg: rgb(23, 18, 23), panel: rgb(32, 26, 32), raised: rgb(44, 36, 44), well: rgb(19, 15, 19), line: rgb(64, 53, 64), text: rgb(234, 226, 231), dim: rgb(168, 152, 164), faint: rgb(122, 108, 119), accent: rgb(232, 126, 160), on_accent: rgb(44, 14, 26) },
];

thread_local!(static NOW: Cell<Theme> = const { Cell::new(THEMES[0]) });

pub fn th() -> Theme {
    NOW.get()
}
pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}
pub fn col(c: Color) -> Color32 {
    rgb(c.0, c.1, c.2)
}
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}
pub fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}
pub fn lift(c: Color32, by: i16) -> Color32 {
    let f = |x: u8| (x as i16 + by).clamp(0, 255) as u8;
    rgb(f(c.r()), f(c.g()), f(c.b()))
}

/// Uses the system's own typefaces where they exist, with Japanese ones behind them.
pub fn fonts(ctx: &Context) {
    let mut f = FontDefinitions::default();
    // The first of the files that is there. Typefaces that hold every weight in one file are told which one is meant.
    let mut add = |name: &str, files: &[&str], weight: f32, families: &[FontFamily], first: bool| {
        let Some(data) = files.iter().find_map(|f| std::fs::read(f).ok()) else { return };
        let tweak = FontTweak { coords: VariationCoords::new([(b"wght", weight)]), ..Default::default() };
        f.font_data.insert(name.into(), Arc::new(FontData::from_owned(data).tweak(tweak)));
        for family in families {
            let list = f.families.entry(family.clone()).or_default();
            if first { list.insert(0, name.into()) } else { list.push(name.into()) }
        }
    };
    let [ui, ui_bold, japanese, japanese_bold]: [&[&str]; 4] = if cfg!(windows) {
        [&["C:/Windows/Fonts/segoeui.ttf"], &["C:/Windows/Fonts/seguisb.ttf"], &["C:/Windows/Fonts/YuGothM.ttc"], &["C:/Windows/Fonts/YuGothB.ttc"]]
    } else if cfg!(target_os = "macos") {
        [&["/System/Library/Fonts/SFNS.ttf"], &["/System/Library/Fonts/SFNS.ttf"], &["/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc"], &["/System/Library/Fonts/ヒラギノ角ゴシック W6.ttc"]]
    } else {
        // Debian and Ubuntu, then Fedora, then Arch. DejaVu, which many have, is too wide for the window.
        [
            &["/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf", "/usr/share/fonts/google-noto-vf/NotoSans[wght].ttf", "/usr/share/fonts/noto/NotoSans-Regular.ttf", "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf", "/usr/share/fonts/liberation/LiberationSans-Regular.ttf"],
            &["/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf", "/usr/share/fonts/google-noto-vf/NotoSans[wght].ttf", "/usr/share/fonts/noto/NotoSans-Bold.ttf", "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf", "/usr/share/fonts/liberation/LiberationSans-Bold.ttf"],
            &["/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", "/usr/share/fonts/google-noto-sans-cjk-vf-fonts/NotoSansCJK-VF.ttc", "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc"],
            &["/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc", "/usr/share/fonts/google-noto-sans-cjk-vf-fonts/NotoSansCJK-VF.ttc", "/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc"],
        ]
    };
    add("ui", ui, 400.0, &[FontFamily::Proportional], true);
    add("ui-bold", ui_bold, 600.0, &[bold()], true);
    add("japanese", japanese, 400.0, &[FontFamily::Proportional], false);
    add("japanese-bold", japanese_bold, 600.0, &[bold()], false);
    let spare = f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    f.families.entry(bold()).or_default().extend(spare);
    ctx.set_fonts(f);
}

pub fn apply(ctx: &Context, theme: Theme) {
    NOW.set(theme);
    ctx.set_theme(eframe::egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.text_styles = [(TextStyle::Body, 14.0), (TextStyle::Button, 14.0), (TextStyle::Small, 11.5), (TextStyle::Monospace, 13.0), (TextStyle::Heading, 18.0)].map(|(t, z)| (t, FontId::proportional(z))).into();
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.menu_margin = Margin::same(6);
        s.spacing.interact_size.y = 26.0;
        s.spacing.scroll = style::ScrollStyle::thin();
        let v = &mut s.visuals;
        *v = Visuals::dark();
        v.override_text_color = Some(theme.text);
        v.panel_fill = theme.panel;
        v.window_fill = theme.raised;
        v.window_stroke = Stroke::new(1.0, theme.line);
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(8);
        v.popup_shadow = Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(130) };
        v.window_shadow = Shadow { offset: [0, 12], blur: 36, spread: 0, color: Color32::from_black_alpha(150) };
        v.extreme_bg_color = theme.well;
        v.faint_bg_color = theme.panel;
        v.selection.bg_fill = mix(theme.accent, theme.bg, 0.45);
        v.selection.stroke = Stroke::new(1.0, theme.text);
        v.hyperlink_color = theme.accent;
        v.slider_trailing_fill = true;
        let w = &mut v.widgets;
        for (x, fill, edge) in [(&mut w.noninteractive, theme.panel, theme.line), (&mut w.inactive, lift(theme.raised, 10), theme.line), (&mut w.hovered, lift(theme.raised, 20), lift(theme.line, 24)), (&mut w.active, lift(theme.raised, 4), theme.accent), (&mut w.open, lift(theme.raised, 14), theme.line)] {
            x.bg_fill = fill;
            x.weak_bg_fill = fill;
            x.bg_stroke = Stroke::new(1.0, edge);
            x.corner_radius = CornerRadius::same(6);
            x.fg_stroke = Stroke::new(1.0, theme.text);
            x.expansion = 0.0;
        }
    });
}

/// A smooth rounded surface with a vertical gradient and an optional border.
pub fn plate(p: &Painter, rect: Rect, radius: f32, top: Color32, bottom: Color32, border: Option<Color32>) {
    if !p.clip_rect().intersects(rect) || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let soft = 0.5 / p.ctx().pixels_per_point();
    let radius = radius.min(rect.width() / 2.0).min(rect.height() / 2.0).max(0.0);
    let mut around: Vec<(Pos2, Vec2)> = vec![];
    if radius < 1.5 {
        around.extend([(rect.left_top(), vec2(-1.0, -1.0)), (rect.right_top(), vec2(1.0, -1.0)), (rect.right_bottom(), vec2(1.0, 1.0)), (rect.left_bottom(), vec2(-1.0, 1.0))]);
    } else {
        let steps = (radius * 0.7 + 3.0).ceil().min(24.0) as usize;
        let r = rect.shrink(radius);
        for (corner, from) in [(r.left_top(), 180.0f32), (r.right_top(), 270.0), (r.right_bottom(), 0.0), (r.left_bottom(), 90.0)] {
            for i in 0..=steps {
                let a = (from + 90.0 * i as f32 / steps as f32).to_radians();
                let n = vec2(a.cos(), a.sin());
                around.push((corner + n * radius, n));
            }
        }
    }
    let shade = |y: f32| {
        let t = ((y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        let (a, b) = (Rgba::from(top), Rgba::from(bottom));
        // Mixed as the eye sees it, not as light adds up.
        if top.is_opaque() && bottom.is_opaque() { mix(top, bottom, t) } else { Color32::from(a * (1.0 - t) + b * t) }
    };
    let n = around.len() as u32;
    let mut m = Mesh::default();
    // Rings from the outside in: how far, and the colour there.
    let mut rings: Vec<(f32, Option<Color32>, bool)> = vec![(soft, border, true)];
    if let Some(b) = border {
        rings.extend([(-soft, Some(b), false), (soft - 1.0, Some(b), false), (-soft - 1.0, None, false)]);
    } else {
        rings.push((-soft, None, false));
    }
    let count = rings.len() as u32;
    for (off, color, clear) in rings {
        for (pos, normal) in &around {
            let q = *pos + *normal * off;
            m.colored_vertex(q, if clear { Color32::TRANSPARENT } else { color.unwrap_or_else(|| shade(q.y)) });
        }
    }
    for ring in 0..count - 1 {
        for i in 0..n {
            let (a, b) = (ring * n + i, ring * n + (i + 1) % n);
            m.add_triangle(a, b, a + n);
            m.add_triangle(b, b + n, a + n);
        }
    }
    let inner = (count - 1) * n;
    for i in 1..n - 1 {
        m.add_triangle(inner, inner + i, inner + i + 1);
    }
    p.add(Shape::mesh(m));
}

pub fn flat(p: &Painter, rect: Rect, radius: f32, c: Color32) {
    if radius < 0.5 { p.rect_filled(rect, 0.0, c); } else { plate(p, rect, radius, c, c, None) }
}
pub fn shadow(p: &Painter, rect: Rect, radius: f32, blur: u8, down: i8, dark: u8) {
    p.add(Shadow { offset: [0, down], blur, spread: 0, color: Color32::from_black_alpha(dark) }.as_shape(rect, radius));
}

/// One line of text, cut with "…" when wider than `most`.
pub fn label(p: &Painter, text: impl Into<String>, pos: Pos2, align: Align2, size: f32, strong: bool, color: Color32, most: f32) -> Rect {
    let family = if strong { bold() } else { FontFamily::Proportional };
    let mut job = LayoutJob::simple_singleline(text.into(), FontId::new(size * 1.1, family), color);
    job.wrap = TextWrapping::truncate_at_width(most.max(1.0));
    let g = p.layout_job(job);
    let r = align.anchor_size(pos, g.size());
    p.galley(r.min, g, color);
    r
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Plain,
    Accent,
    On,
    Ghost,
}

pub fn button(ui: &Ui, rect: Rect, id: impl AsIdSalt, text: &str, kind: Kind, size: f32) -> Response {
    let r = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    let t = th();
    let hot = if r.is_pointer_button_down_on() { -8 } else if r.hovered() { 12 } else { 0 };
    let p = ui.painter();
    let ink = match kind {
        Kind::Accent => {
            plate(p, rect, 7.0, lift(t.accent, 8 + hot), lift(t.accent, -14 + hot), Some(lift(t.accent, 26)));
            t.on_accent
        }
        Kind::On => {
            plate(p, rect, 6.0, mix(t.accent, t.bg, 0.70), mix(t.accent, t.bg, 0.74), Some(lift(t.accent, hot)));
            t.text
        }
        Kind::Plain => {
            plate(p, rect, 6.0, lift(t.raised, 12 + hot), lift(t.raised, 4 + hot), Some(lift(t.line, hot)));
            if r.hovered() { t.text } else { mix(t.text, t.dim, 0.4) }
        }
        Kind::Ghost => {
            if r.hovered() {
                flat(p, rect, 6.0, lift(t.panel, 14));
            }
            if r.hovered() { t.text } else { t.dim }
        }
    };
    label(p, text, rect.center(), Align2::CENTER_CENTER, size, kind == Kind::Accent, ink, rect.width() - 6.0);
    r
}

/// The small square M and S switches.
pub fn switch(ui: &Ui, rect: Rect, id: impl AsIdSalt, text: &str, on: bool, color: Color32) -> Response {
    let r = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    let t = th();
    let p = ui.painter();
    let hot = if r.hovered() { 10 } else { 0 };
    if on { plate(p, rect, 5.0, lift(color, 6 + hot), lift(color, -10 + hot), Some(lift(color, 20))) } else { plate(p, rect, 5.0, lift(t.raised, 10 + hot), lift(t.raised, 4 + hot), Some(t.line)) }
    label(p, text, rect.center(), Align2::CENTER_CENTER, 10.0, true, if on { rgb(36, 20, 10) } else { t.dim }, (rect.width() - 6.0).max(16.0));
    r
}

/// How a value moves and how it is written.
#[derive(Clone, Copy)]
pub struct Range {
    pub low: f32,
    pub high: f32,
    pub start: f32,
    /// Equal movements multiply rather than add.
    pub log: bool,
    pub write: fn(f32) -> String,
}

impl Range {
    pub const fn new(low: f32, high: f32, start: f32, write: fn(f32) -> String) -> Self {
        Self { low, high, start, log: false, write }
    }
    pub const fn log(low: f32, high: f32, start: f32, write: fn(f32) -> String) -> Self {
        Self { low, high, start, log: true, write }
    }
    /// Place from 0 to 1. A logarithmic range that begins at 0 bends instead.
    pub fn place(&self, v: f32) -> f32 {
        let x = if self.log && self.low > 0.0 { (v.max(self.low) / self.low).ln() / (self.high / self.low).ln() } else { (v - self.low) / (self.high - self.low) };
        let x = x.clamp(0.0, 1.0);
        if self.log && self.low <= 0.0 { x.cbrt() } else { x }
    }
    pub fn value(&self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        if self.log && self.low > 0.0 { self.low * (self.high / self.low).powf(x) } else { self.low + (self.high - self.low) * if self.log { x * x * x } else { x } }
    }
}

pub fn write_db(v: f32) -> String {
    if v <= -60.0 { "off".into() } else { format!("{v:.1} dB") }
}
pub fn write_pan(v: f32) -> String {
    let n = (v.abs() * 100.0).round();
    if n < 1.0 { "centre".into() } else { format!("{n:.0} {}", if v < 0.0 { "L" } else { "R" }) }
}
pub fn write_part(v: f32) -> String {
    format!("{:.0} %", v * 100.0)
}
pub fn write_hz(v: f32) -> String {
    if v >= 1000.0 { format!("{:.1} kHz", v / 1000.0) } else { format!("{v:.0} Hz") }
}
pub fn write_ms(v: f32) -> String {
    if v < 10.0 { format!("{v:.1} ms") } else { format!("{v:.0} ms") }
}
pub fn write_seconds(v: f32) -> String {
    if v < 1.0 { write_ms(v * 1000.0) } else { format!("{v:.2} s") }
}
pub fn write_plain(v: f32) -> String {
    format!("{v:.2}")
}

pub const PAN: Range = Range::new(-1.0, 1.0, 0.0, write_pan);

/// What the wheel did in this frame, unsmoothed.
pub fn wheel(ui: &Ui) -> Vec2 {
    ui.input(|i| i.events.iter().fold(Vec2::ZERO, |sum, e| if let Event::MouseWheel { delta, .. } = e { sum + *delta } else { sum }))
}

/// Moves a value with the mouse: up is more, Shift is finer, a double click resets, the wheel steps.
fn steer(ui: &Ui, r: &mut Response, value: &mut f32, range: &Range, points: f32) {
    let before = *value;
    // The exact place is kept between frames, so slow movements are not lost.
    let key = r.id.with("place");
    if r.drag_started() {
        ui.data_mut(|d| d.insert_temp(key, range.place(*value)));
    }
    if r.dragged() {
        let fine = if ui.input(|i| i.modifiers.shift) { 0.12 } else { 1.0 };
        let at = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(range.place(*value)) - r.drag_delta().y / points * fine;
        let at = at.clamp(-0.05, 1.05);
        ui.data_mut(|d| d.insert_temp(key, at));
        *value = range.value(at);
    }
    if r.double_clicked() {
        *value = range.start;
    }
    if r.hovered() {
        let turn = wheel(ui).y;
        if turn != 0.0 {
            *value = range.value(range.place(*value) + turn.signum() * if ui.input(|i| i.modifiers.shift) { 0.003 } else { 0.02 });
        }
    }
    let mut typed = None;
    Popup::context_menu(r).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        let mut v = *value;
        ui.horizontal(|ui| {
            ui.label("Value");
            if ui.add(DragValue::new(&mut v).range(range.low..=range.high).speed((range.high - range.low) * 0.002).max_decimals(3)).changed() {
                typed = Some(v);
            }
        });
        if ui.button("Reset").clicked() {
            typed = Some(range.start);
            ui.close();
        }
    });
    *value = typed.unwrap_or(*value);
    if *value != before {
        r.mark_changed();
    }
}

pub fn knob(ui: &Ui, id: impl AsIdSalt, centre: Pos2, radius: f32, value: &mut f32, range: &Range, color: Color32) -> Response {
    let mut r = ui.interact(Rect::from_center_size(centre, Vec2::splat(radius * 2.0 + 4.0)), ui.scope_id().with(id), Sense::click_and_drag()).on_hover_and_drag_cursor(CursorIcon::ResizeVertical);
    let open = |r: &Response| Popup::is_id_open(ui.ctx(), Popup::default_response_id(r));
    let was_open = open(&r);
    steer(ui, &mut r, value, range, 160.0);
    let (t, p) = (th(), ui.painter());
    let at = |x: f32| (-135.0 + 270.0 * x).to_radians();
    let arc = |from: f32, to: f32, c: Color32| {
        let (a, b) = (at(from.min(to)), at(from.max(to)));
        let n = (((b - a).abs() * radius / 2.0).ceil() as usize).clamp(2, 48);
        p.line((0..=n).map(|i| { let a = a + (b - a) * i as f32 / n as f32; centre + vec2(a.sin(), -a.cos()) * radius }).collect(), Stroke::new((radius * 0.17).clamp(2.0, 3.4), c));
    };
    let x = range.place(*value);
    arc(0.0, 1.0, lift(t.line, 2));
    let from = if range.low == -range.high && !range.log { range.place(0.0) } else { 0.0 };
    if (x - from).abs() > 0.002 {
        arc(from, x, color);
    }
    let body = Rect::from_center_size(centre, Vec2::splat((radius - radius * 0.24) * 2.0));
    shadow(p, body, body.width() / 2.0, 7, 2, 130);
    let hot = if r.hovered() || r.dragged() { 14 } else { 0 };
    plate(p, body, body.width() / 2.0, lift(t.raised, 34 + hot), lift(t.raised, 6 + hot), Some(lift(t.raised, 46 + hot)));
    let a = at(x);
    let d = vec2(a.sin(), -a.cos()) * radius;
    p.line_segment([centre + d * 0.28, centre + d * 0.64], Stroke::new(2.0, t.text));
    // The box for typing a value may be open in the same place, or may just have closed.
    if (r.hovered() || r.dragged()) && !was_open && !open(&r) {
        r.show_tooltip_text((range.write)(*value));
    }
    r
}

/// A knob with its name above and its value below, in a cell about 74 by 84.
pub fn named_knob(ui: &Ui, id: impl AsIdSalt, cell: Rect, name: &str, value: &mut f32, range: &Range, color: Color32) -> Response {
    let c = cell.center_top();
    label(ui.painter(), name, c + vec2(0.0, 8.0), Align2::CENTER_CENTER, 10.5, false, th().dim, cell.width());
    let r = knob(ui, id, c + vec2(0.0, 40.0), 19.0, value, range, color);
    label(ui.painter(), (range.write)(*value), c + vec2(0.0, 72.0), Align2::CENTER_CENTER, 10.5, false, th().text, cell.width());
    r
}

/// Where a level sits on a fader: most of the way is given to the range that matters.
pub fn fader_place(db: f32) -> f32 {
    ((db + 60.0) / 72.0).clamp(0.0, 1.0).powf(1.8)
}

pub fn fader(ui: &Ui, id: impl AsIdSalt, rect: Rect, db: &mut f32, color: Color32) -> Response {
    let mut r = ui.interact(rect.expand2(vec2(0.0, 6.0)), ui.scope_id().with(id), Sense::click_and_drag()).on_hover_and_drag_cursor(CursorIcon::ResizeVertical);
    let range = Range { low: 0.0, high: 1.0, start: fader_place(0.0), log: false, write: write_part };
    let before = *db;
    let mut x = fader_place(*db);
    steer(ui, &mut r, &mut x, &range, rect.height());
    if r.changed() {
        *db = (x.powf(1.0 / 1.8) * 72.0 - 60.0).clamp(-60.0, 12.0);
        *db = (*db * 10.0).round() / 10.0;
        if *db == before {
            r.flags.remove(response::Flags::CHANGED);
        }
    }
    let (t, p) = (th(), ui.painter());
    flat(p, Rect::from_center_size(rect.center(), vec2(4.0, rect.height())), 2.0, t.well);
    let y = |v: f32| rect.bottom() - fader_place(v) * rect.height();
    for mark in [6.0, 0.0, -6.0, -12.0, -24.0, -40.0] {
        p.hline(rect.left() + 1.0..=rect.left() + if mark == 0.0 { 6.0 } else { 4.0 }, y(mark), Stroke::new(1.0, if mark == 0.0 { t.faint } else { t.line }));
    }
    let cap = Rect::from_center_size(pos2(rect.center().x, y(*db)), vec2(26.0, 14.0));
    shadow(p, cap, 4.0, 6, 2, 150);
    let hot = if r.hovered() || r.dragged() { 14 } else { 0 };
    plate(p, cap, 4.0, lift(t.raised, 74 + hot), lift(t.raised, 38 + hot), Some(lift(t.raised, 96 + hot)));
    flat(p, Rect::from_center_size(cap.center(), vec2(20.0, 1.6)), 0.0, color);
    r
}

/// Two level bars. `level` and `hold` are 0 to 1 along the fader's scale.
pub fn meter(p: &Painter, rect: Rect, level: [f32; 2], hold: [f32; 2]) {
    let w = (rect.width() - 2.0) / 2.0;
    let warm = rect.bottom() - fader_place(-6.0) * rect.height();
    let hot = rect.bottom() - fader_place(0.0) * rect.height();
    for i in 0..2 {
        let bar = Rect::from_min_size(rect.min + vec2(i as f32 * (w + 2.0), 0.0), vec2(w, rect.height()));
        flat(p, bar, 2.0, th().well);
        let top = bar.bottom() - level[i] * bar.height();
        for (from, to, c) in [(bar.bottom(), warm, GOOD), (warm, hot, WARM), (hot, bar.top(), BAD)] {
            let t = top.max(to);
            if t < from {
                p.rect_filled(Rect::from_x_y_ranges(bar.x_range(), t..=from), 0.0, c);
            }
        }
        if hold[i] > 0.01 {
            let y = bar.bottom() - hold[i] * bar.height();
            p.hline(bar.x_range(), y, Stroke::new(1.0, if y < hot { BAD } else { mix(GOOD, th().text, 0.5) }));
        }
    }
}

pub fn dot(p: &Painter, centre: Pos2, r: f32, c: Color32) {
    p.circle_filled(centre, r, c);
}
pub fn triangle(p: &Painter, points: [Pos2; 3], c: Color32) {
    p.add(Shape::convex_polygon(points.to_vec(), c, Stroke::NONE));
}

/// A flat level control for narrow places, with the sound's present level behind it.
pub fn slider(ui: &Ui, id: impl AsIdSalt, rect: Rect, db: &mut f32, level: f32, color: Color32) -> Response {
    let t = th();
    let mut r = ui.interact(rect, ui.scope_id().with(id), Sense::click_and_drag());
    let line = Rect::from_center_size(rect.center(), vec2(rect.width() - 8.0, 4.0));
    if r.double_clicked() {
        *db = 0.0;
        r.mark_changed();
    } else if let (true, Some(at)) = (r.dragged_by(PointerButton::Primary), r.interact_pointer_pos()) {
        let x = ((at.x - line.left()) / line.width()).clamp(0.0, 1.0);
        *db = ((x.powf(1.0 / 1.8) * 72.0 - 60.0) * 10.0).round() / 10.0;
        r.mark_changed();
    }
    let p = ui.painter();
    flat(p, line, 2.0, t.well);
    if level > 0.0 { flat(p, Rect::from_min_size(line.min, vec2(line.width() * level.min(1.0), line.height())), 2.0, mix(color, t.bg, 0.15)) }
    let x = line.left() + fader_place(*db) * line.width();
    plate(p, Rect::from_center_size(pos2(x, line.center().y), vec2(7.0, 13.0)), 2.5, lift(t.raised, if r.hovered() || r.dragged() { 70 } else { 50 }), lift(t.raised, 30), Some(lift(t.bg, -8)));
    let text = format!("Level: {}. Double-click for 0 dB", write_db(*db));
    r.on_hover_text(text)
}
