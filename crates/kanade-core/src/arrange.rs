//! Scenes (states of the layers), runs of scenes, sections and their order, and songs put together from pieces of themselves.

use serde::{Deserialize, Serialize};

use crate::{Automation, Content, Error, Id, Marker, Project, Result, Target, TempoPoint, fail};

/// What a scene says about one layer.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SceneLevel {
    pub layer: Id,
    pub on: bool,
    pub gain_db: f32,
}

/// A named state of the layers: which play, and how loud.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub id: Id,
    pub name: String,
    pub levels: Vec<SceneLevel>,
}

/// One scene for some time.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Passage {
    pub scene: Id,
    /// How long it lasts, with the way into it.
    pub beats: f64,
    /// Beats that the change to it takes.
    #[serde(default)]
    pub fade: f64,
}

/// Scenes one after another, while the looped part of the song, or all of it, repeats underneath.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub id: Id,
    pub name: String,
    pub passages: Vec<Passage>,
}

/// What a part of a song is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Played once, such as a beginning.
    Once,
    /// Made to be repeated.
    Repeat,
    Ending,
    /// Leads from one part to another.
    Bridge,
}

impl Role {
    pub const ALL: [Self; 4] = [Self::Once, Self::Repeat, Self::Ending, Self::Bridge];
    pub fn name(self) -> &'static str {
        match self {
            Self::Once => "plays once",
            Self::Repeat => "repeats",
            Self::Ending => "ending",
            Self::Bridge => "bridge",
        }
    }
}

/// From one marker to the next.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub name: String,
    pub role: Option<Role>,
    pub from: f64,
    pub to: f64,
}

/// Sections of the song, by name, in another order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub id: Id,
    pub name: String,
    pub sections: Vec<String>,
}

/// Off, as a level.
const OFF: f32 = -100.0;

fn loud(db: f32) -> f32 {
    if db <= -96.0 { 0.0 } else { 10f32.powf(db / 20.0) }
}

impl Project {
    pub fn scene(&self, id: Id) -> Result<&Scene> {
        self.scenes.iter().find(|s| s.id == id).ok_or_else(|| Error(format!("There is no scene {id}")))
    }
    pub fn scene_mut(&mut self, id: Id) -> Result<&mut Scene> {
        self.scenes.iter_mut().find(|s| s.id == id).ok_or_else(|| Error(format!("There is no scene {id}")))
    }
    pub fn run(&self, id: Id) -> Result<&Run> {
        self.runs.iter().find(|s| s.id == id).ok_or_else(|| Error(format!("There is no run of scenes {id}")))
    }
    pub fn run_mut(&mut self, id: Id) -> Result<&mut Run> {
        self.runs.iter_mut().find(|s| s.id == id).ok_or_else(|| Error(format!("There is no run of scenes {id}")))
    }
    /// The layers as they are now, for a scene. One that is soloed silences the others.
    pub fn present_levels(&self) -> Vec<SceneLevel> {
        let solo = self.layers.iter().any(|l| l.solo);
        self.layers.iter().map(|l| SceneLevel { layer: l.id, on: !l.mute && (!solo || l.solo), gain_db: l.gain_db }).collect()
    }
    pub fn add_scene(&mut self, name: &str) -> Id {
        let id = self.new_id();
        self.scenes.push(Scene { id, name: name.into(), levels: self.present_levels() });
        id
    }
    pub fn add_run(&mut self, name: &str, passages: Vec<Passage>) -> Id {
        let id = self.new_id();
        self.runs.push(Run { id, name: name.into(), passages });
        id
    }
    pub fn remove_scene(&mut self, id: Id) -> Result<()> {
        self.scene(id)?;
        self.scenes.retain(|s| s.id != id);
        self.tidy();
        Ok(())
    }

    /// How loud each layer is in a scene, 0 when off. Layers the scene does not know stay as they are.
    pub fn scene_gains(&self, id: Id) -> Result<Vec<(Id, f32)>> {
        let s = self.scene(id)?;
        let now = self.present_levels();
        Ok(self.layers.iter().zip(now).map(|(l, now)| {
            let x = s.levels.iter().find(|x| x.layer == l.id).copied().unwrap_or(now);
            (l.id, if x.on { loud(x.gain_db) } else { 0.0 })
        }).collect())
    }
    /// All layers on, at their plain level: for when something else decides about them.
    pub fn layers_open(&mut self) {
        self.layers.iter_mut().for_each(|l| (l.mute, l.solo, l.gain_db) = (false, false, 0.0));
        self.automation.retain(|a| !matches!(a.target, Target::LayerGain { .. }));
    }
    /// Sets the layers the way a scene says.
    pub fn apply_scene(&mut self, id: Id) -> Result<()> {
        for x in self.scene(id)?.levels.clone() {
            if let Ok(l) = self.layer_mut(x.layer) { (l.mute, l.solo, l.gain_db) = (!x.on, false, x.gain_db) }
        }
        Ok(())
    }

    /// The end of the last bar with anything in it.
    pub fn last_bar(&self) -> f64 {
        let bar = self.beats_per_bar as f64;
        ((self.end() - 1e-6) / bar).ceil().max(1.0) * bar
    }
    /// The song cut at its markers. What lies before the first is called Start.
    pub fn sections(&self) -> Vec<Section> {
        let end = self.last_bar();
        let mut marks = self.markers.clone();
        marks.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        if let Some(first) = marks.first().map(|m| m.beat) && first > 1e-6 && self.clips.iter().any(|c| c.start < first - 1e-6) { marks.insert(0, Marker { beat: 0.0, name: "Start".into(), role: None }) }
        let ends: Vec<f64> = marks.iter().skip(1).map(|m| m.beat).chain([end]).collect();
        marks.into_iter().zip(ends).filter(|(m, to)| *to > m.beat + 1e-6).map(|(m, to)| Section { name: m.name, role: m.role, from: m.beat, to }).collect()
    }
    pub fn section(&self, name: &str) -> Result<Section> {
        let all = self.sections();
        let names: Vec<String> = all.iter().map(|s| s.name.clone()).collect();
        all.into_iter().find(|s| s.name.eq_ignore_ascii_case(name)).ok_or_else(|| Error(if names.is_empty() { "The song has no sections. Set markers first".into() } else { format!("There is no section \"{name}\". There are: {}", names.join(", ")) }))
    }
    /// Names a marker anew, also where it is used.
    pub fn rename_marker(&mut self, beat: f64, name: &str) {
        let Some(m) = self.markers.iter_mut().find(|m| m.beat == beat) else { return };
        let old = std::mem::replace(&mut m.name, name.into());
        if self.markers.iter().any(|m| m.name.eq_ignore_ascii_case(&old)) { return }
        self.orders.iter_mut().flat_map(|o| &mut o.sections).filter(|x| x.eq_ignore_ascii_case(&old)).for_each(|x| *x = name.into());
    }
    pub fn order(&self, id: Id) -> Result<&Order> {
        self.orders.iter().find(|s| s.id == id).ok_or_else(|| Error(format!("There is no order of sections {id}")))
    }
    pub fn order_mut(&mut self, id: Id) -> Result<&mut Order> {
        self.orders.iter_mut().find(|s| s.id == id).ok_or_else(|| Error(format!("There is no order of sections {id}")))
    }
    pub fn add_order(&mut self, name: &str, sections: Vec<String>) -> Id {
        let id = self.new_id();
        self.orders.push(Order { id, name: name.into(), sections });
        id
    }
    fn ordered(&self, id: Id) -> Result<Vec<(f64, f64)>> {
        let o = self.order(id)?;
        if o.sections.is_empty() { return fail(format!("The order \"{}\" is empty", o.name)) }
        o.sections.iter().map(|n| self.section(n).map(|s| (s.from, s.to))).collect()
    }
    /// The song in another order, and how many beats it lasts.
    pub fn with_order(&self, id: Id) -> Result<(Self, f64)> {
        let pieces = self.ordered(id)?;
        let mut p = self.pieced(&pieces);
        p.orders.clear();
        Ok((p, pieces.iter().map(|x| x.1 - x.0).sum()))
    }
    /// Where in the song something lies that comes after so many beats of the order.
    pub fn order_place(&self, id: Id, mut beat: f64) -> f64 {
        let pieces = self.ordered(id).unwrap_or_default();
        for (a, b) in &pieces {
            if beat < b - a { return a + beat }
            beat -= b - a;
        }
        pieces.last().map_or(0.0, |x| x.1)
    }

    /// The part that repeats under a run of scenes.
    pub fn body(&self) -> (f64, f64) {
        self.loop_range.unwrap_or((0.0, self.last_bar()))
    }

    /// The song as a run of scenes: one straight song without scenes, and how many beats it lasts.
    pub fn with_run(&self, id: Id) -> Result<(Self, f64)> {
        let run = self.run(id)?.clone();
        let total: f64 = run.passages.iter().map(|x| x.beats).sum();
        if total <= 0.0 { return fail(format!("The run \"{}\" is empty", run.name)) }
        let (a, b) = self.body();
        if b <= a { return fail("The song is empty") }
        let mut pieces = vec![];
        let mut left = total;
        while left > 1e-6 {
            pieces.push((a, b.min(a + left)));
            left -= b - a;
        }
        let gains = run.passages.iter().map(|x| self.scene_gains(x.scene)).collect::<Result<Vec<_>>>()?;
        let mut p = self.pieced(&pieces);
        p.layers_open();
        p.markers.clear();
        p.orders.clear();
        for (i, l) in self.layers.iter().enumerate() {
            let mut points: Vec<(f64, f32)> = vec![];
            let mut at = 0.0;
            for (k, x) in run.passages.iter().enumerate() {
                let now = gains[k][i].1;
                let before = if k > 0 { gains[k - 1][i].1 } else { now };
                let db = |g: f32| if g <= 0.0 { OFF } else { 20.0 * g.log10() };
                let fade = x.fade.clamp(0.0, x.beats);
                points.push((at, db(before)));
                // Straight in loudness, not in decibels, where a sound from nothing would come much too late.
                if fade > 0.0 && now != before { for n in 1..16 { let f = n as f32 / 16.0; points.push((at + fade * f as f64, db(before + (now - before) * f))) } }
                points.push((at + fade, db(now)));
                at += x.beats;
                points.push((at, db(now)));
            }
            let id = p.new_id();
            p.automation.push(Automation { id, target: Target::LayerGain { layer: l.id }, points });
        }
        let mut at = 0.0;
        for x in &run.passages {
            p.markers.push(Marker { beat: at, name: self.scene(x.scene)?.name.clone(), role: None });
            at += x.beats;
        }
        (p.scenes, p.runs) = Default::default();
        Ok((p, total))
    }

    /// A song made of parts of this one, one after another. Whatever crosses the end of a part is cut there.
    pub fn pieced(&self, pieces: &[(f64, f64)]) -> Self {
        // Parts that follow each other anyway need no cut.
        let mut joined: Vec<(f64, f64)> = vec![];
        for &(a, b) in pieces.iter().filter(|x| x.1 > x.0) {
            match joined.last_mut() { Some(l) if (l.1 - a).abs() < 1e-9 => l.1 = b, _ => joined.push((a, b)) }
        }
        let mut p = self.clone();
        (p.clips, p.tempo, p.markers, p.exits, p.comments, p.loop_range) = Default::default();
        p.automation.iter_mut().for_each(|a| a.points.clear());
        let clock = self.clock();
        let mut at = 0.0;
        for (a, b) in joined {
            p.tempo.push(TempoPoint { beat: at, bpm: clock.bpm_at(a) });
            p.tempo.extend(self.tempo.iter().filter(|t| t.beat > a && t.beat < b).map(|t| TempoPoint { beat: at + t.beat - a, bpm: t.bpm }));
            p.markers.extend(self.markers.iter().filter(|m| m.beat >= a && m.beat < b).map(|m| Marker { beat: at + m.beat - a, ..m.clone() }));
            p.exits.extend(self.exits.iter().filter(|x| **x >= a - 1e-9 && **x < b - 1e-9).map(|x| at + x - a));
            for (new, old) in p.automation.iter_mut().zip(&self.automation) {
                new.points.extend(old.at(a).map(|v| (at, v)));
                new.points.extend(old.points.iter().filter(|x| x.0 > a && x.0 < b).map(|x| (at + x.0 - a, x.1)));
                new.points.extend(old.at(b - 1e-9).map(|v| (at + b - a, v)));
            }
            for c in self.clips.iter().filter(|c| c.start < b - 1e-9 && c.end() > a + 1e-9) {
                let (from, to) = (c.start.max(a), c.end().min(b));
                let mut d = c.clone();
                (d.start, d.length, d.offset) = (at + from - a, to - from, c.offset + from - c.start);
                if let Content::Audio { fade_in, fade_out, .. } = &mut d.content {
                    if from > c.start { *fade_in = 0.0 }
                    if to < c.end() { *fade_out = 0.0 }
                }
                if p.clips.iter().any(|x| x.id == d.id) {
                    // Everything that plays needs a number of its own.
                    d.id = p.new_id();
                    let n = d.effects().len();
                    let ids: Vec<Id> = (0..n).map(|_| p.new_id()).collect();
                    if let Some(list) = d.effects_mut() { list.iter_mut().zip(ids).for_each(|(e, id)| e.id = id) }
                }
                p.clips.push(d);
            }
            at += b - a;
        }
        p.automation.retain(|a| !a.points.is_empty());
        if p.tempo.is_empty() { p.tempo = self.tempo.clone() }
        p
    }
}
