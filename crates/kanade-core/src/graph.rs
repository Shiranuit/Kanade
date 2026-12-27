//! A patch as nodes and wires: what is connected to what, changing it, and finding places for the nodes.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

use crate::patch::{KNOWN, Part, PartKind, SORTS};
use crate::{Error, Formula, Knob, Patch, Result, extension, fail};

/// The node with what comes from outside: the notes, or the sound of the track.
pub const SOURCE: &str = "@in";
/// The node that is heard. Its sockets are `left` and `right`.
pub const OUT: &str = "@out";

/// A wire from what a node gives (`tone`, `pad.left`, `hz`) to a socket of another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wire {
    pub from: String,
    pub to: String,
    pub socket: String,
}

/// What happens to what is connected already.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Join {
    #[default]
    Instead,
    Add,
    Multiply,
}

/// The node that gives something: `pad.left` comes from `pad`, `hz` from outside.
pub fn owner(name: &str) -> &str {
    let part = name.split('.').next().unwrap_or(name);
    if KNOWN.contains(&part) { SOURCE } else { part }
}

/// The names that `node` gives.
fn of(node: &str) -> impl Fn(&str) -> bool + '_ {
    move |n| n == node || n.strip_prefix(node).is_some_and(|s| s.starts_with('.'))
}

impl Patch {
    /// What comes from outside, for instruments and for effects.
    pub fn known(effect: bool) -> &'static [&'static str] {
        if effect { &["input", "left", "right", "time", "beat", "bpm"] } else { &["hz", "velocity", "gate", "pitch", "time", "beat", "bpm"] }
    }
    fn spot(&self, name: &str) -> Result<usize> {
        self.parts.iter().position(|p| p.name == name).ok_or_else(|| Error(format!("{} has no node \"{name}\". It has: {}", self.name, self.nodes().collect::<Vec<_>>().join(", "))))
    }
    /// The names of its knobs and parts.
    pub fn nodes(&self) -> impl Iterator<Item = &str> {
        self.knobs.iter().map(|k| k.name.as_str()).chain(self.parts.iter().map(|p| p.name.as_str()))
    }
    pub fn free_name(&self, wanted: &str) -> String {
        let mut base: String = wanted.trim().chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
        if !base.starts_with(|c: char| c.is_ascii_alphabetic()) { base.insert(0, 'x') }
        let taken = |n: &str| KNOWN.contains(&n) || n == "pi" || self.nodes().any(|b| b == n);
        if !taken(&base) { return base }
        (2..).map(|i| format!("{base}{i}")).find(|n| !taken(n)).unwrap_or(base)
    }

    pub fn formula(&self, to: &str, socket: &str) -> Option<Formula> {
        if to == OUT { return if socket == "right" { self.right.clone() } else { Some(self.out.clone()) } }
        self.parts.iter().find(|p| p.name == to)?.kind.input(socket)
    }
    pub fn set_formula(&mut self, to: &str, socket: &str, f: Formula) -> Result<()> {
        if to == OUT {
            if socket == "right" { self.right = Some(f) } else { self.out = f }
            return Ok(());
        }
        let i = self.spot(to)?;
        let p = &mut self.parts[i];
        let Some(x) = p.kind.input_mut(socket) else { return fail(format!("{to} has no input \"{socket}\". It has: {}", p.kind.sockets().iter().map(|s| s.name.to_string()).collect::<Vec<_>>().join(", "))) };
        *x = f;
        Ok(())
    }
    /// What a socket is when nothing is connected.
    fn empty(&self, to: &str, socket: &str) -> f32 {
        self.parts.iter().find(|p| p.name == to).and_then(|p| p.kind.sockets().into_iter().find(|s| s.name == socket)).map_or(0.0, |s| s.empty)
    }

    pub fn wires(&self) -> Vec<Wire> {
        let mut out = vec![];
        let mut add = |f: &Formula, to: &str, socket: &str| out.extend(f.names().into_iter().map(|from| Wire { from, to: to.to_owned(), socket: socket.to_owned() }));
        for p in &self.parts { for s in p.kind.sockets() { if let Some(f) = p.kind.input(&s.name) { add(&f, &p.name, &s.name) } } }
        add(&self.out, OUT, "left");
        if let Some(r) = &self.right { add(r, OUT, "right") }
        out
    }
    /// Does the node give a left and a right side?
    fn sides(&self, name: &str) -> bool {
        self.parts.iter().any(|p| p.name == name && p.kind.stereo()) || (name == "input" && !self.parts.iter().any(|p| p.name == name))
    }
    pub fn connect(&mut self, from: &str, to: &str, socket: &str, how: Join) -> Result<()> {
        if !self.nodes().any(|b| b == from || b == owner(from)) && !KNOWN.contains(&from) { return fail(format!("There is nothing named \"{from}\"")) }
        let join = |old: Option<Formula>, name: &str| match (how, old) {
            // Nothing is there yet to be added to.
            (Join::Add, Some(f)) if f != Formula::Number(0.0) => f.with('+', name),
            (Join::Multiply, Some(f)) => f.with('*', name),
            _ => Formula::from(name),
        };
        // Both sides of a wide sound go to both ears.
        if to == OUT && socket == "left" && (self.sides(from) || self.right.is_some()) && !from.contains('.') {
            let (l, r) = if from == "input" { ("left".to_owned(), "right".to_owned()) } else if self.sides(from) { (format!("{from}.left"), format!("{from}.right")) } else { (from.to_owned(), from.to_owned()) };
            let (a, b) = (join(Some(self.out.clone()), &l), join(Some(self.right.clone().unwrap_or(self.out.clone())), &r));
            (self.out, self.right) = (a.clone(), (a != b).then_some(b));
            return Ok(());
        }
        let old = self.formula(to, socket);
        self.set_formula(to, socket, join(old, from))
    }
    /// Takes one wire away. `from` may be a whole node.
    pub fn cut(&mut self, from: &str, to: &str, socket: &str) -> Result<()> {
        let Some(mut f) = self.formula(to, socket) else { return fail(format!("{to} has no input \"{socket}\"")) };
        if !f.names().iter().any(|n| of(from)(n)) { return fail(format!("{from} is not connected there")) }
        f.cut(&of(from), self.empty(to, socket));
        self.set_formula(to, socket, f)?;
        if to == OUT && self.right.as_ref() == Some(&self.out) { self.right = None }
        Ok(())
    }
    /// Takes a node away, and everything that came from it.
    pub fn remove(&mut self, name: &str) -> Result<()> {
        if !self.nodes().any(|b| b == name) { self.spot(name)?; }
        self.knobs.retain(|k| k.name != name);
        self.parts.retain(|p| p.name != name);
        self.places.remove(name);
        for p in &mut self.parts {
            let empty: HashMap<String, f32> = p.kind.sockets().into_iter().map(|s| (s.name.into_owned(), s.empty)).collect();
            p.kind.each(|s, f| f.cut(&of(name), empty.get(s).copied().unwrap_or(0.0)));
        }
        self.out.cut(&of(name), 0.0);
        if let Some(r) = &mut self.right { r.cut(&of(name), 0.0) }
        if self.right.as_ref() == Some(&self.out) { self.right = None }
        Ok(())
    }
    pub fn rename(&mut self, old: &str, new: &str) -> Result<()> {
        if old == new { return Ok(()) }
        if self.nodes().any(|b| b == new) || KNOWN.contains(&new) || new == "pi" { return fail(format!("The name \"{new}\" is taken")) }
        if let Some(k) = self.knobs.iter_mut().find(|k| k.name == old) { k.name = new.to_owned() } else { let i = self.spot(old)?; self.parts[i].name = new.to_owned() }
        for p in &mut self.parts { p.kind.each(|_, f| f.rename(old, new)) }
        self.out.rename(old, new);
        if let Some(r) = &mut self.right { r.rename(old, new) }
        if let Some(at) = self.places.remove(old) { self.places.insert(new.to_owned(), at); }
        Ok(())
    }
    /// Some of its nodes by themselves, to be put in elsewhere with [`Patch::insert`].
    pub fn piece(&self, which: &[String]) -> Patch {
        let mut p = Patch { name: self.name.clone(), ..Default::default() };
        p.knobs = self.knobs.iter().filter(|k| which.contains(&k.name)).cloned().collect();
        p.parts = self.parts.iter().filter(|x| which.contains(&x.name)).cloned().collect();
        p.places = self.places.iter().filter(|x| which.contains(x.0)).map(|(n, at)| (n.clone(), *at)).collect();
        p
    }
    /// Puts copies of nodes in, with the wires between them. Names that are taken change; gives back old and new ones.
    /// Wires from other nodes are kept only if the nodes come from here (`home`): elsewhere the same name means something else.
    pub fn insert(&mut self, piece: &Patch, by: [f32; 2], home: bool, effect: bool) -> BTreeMap<String, String> {
        let mut names = BTreeMap::new();
        let known = Self::known(effect);
        for k in &piece.knobs {
            let new = self.free_name(&k.name);
            self.knobs.push(crate::patch::Knob { name: new.clone(), ..k.clone() });
            names.insert(k.name.clone(), new);
        }
        let first = self.parts.len();
        for p in &piece.parts {
            let new = self.free_name(&p.name);
            self.parts.push(Part { name: new.clone(), ..p.clone() });
            names.insert(p.name.clone(), new);
        }
        let here: Vec<String> = self.nodes().map(str::to_owned).collect();
        let first_name = |n: &str| n.split('.').next().unwrap_or(n).to_owned();
        for p in &mut self.parts[first..] {
            let empty: HashMap<String, f32> = p.kind.sockets().into_iter().map(|s| (s.name.into_owned(), s.empty)).collect();
            p.kind.each(|socket, f| {
                f.cut(&|n| { let n = first_name(n); !(names.contains_key(&n) || known.contains(&n.as_str()) || home && here.contains(&n)) }, empty.get(socket).copied().unwrap_or(0.0));
                // In two rounds, since a new name may be the old one of another.
                for (i, old) in names.keys().enumerate() { f.rename(old, &format!("moving__{i}")) }
                for (i, new) in names.values().enumerate() { f.rename(&format!("moving__{i}"), new) }
            });
        }
        for (old, new) in &names { if let Some(at) = piece.places.get(old) { self.places.insert(new.clone(), [at[0] + by[0], at[1] + by[1]]); } }
        names
    }
    /// Adds a node: a kind from [`SORTS`], or the name of an extension. Gives back what it is called.
    pub fn add(&mut self, kind: &str, name: Option<&str>) -> Result<String> {
        let name = match name { Some(n) => n.to_owned(), None => self.free_name(kind) };
        if kind == "knob" {
            self.knobs.push(Knob { name: name.clone(), value: 0.5, low: 0.0, high: 1.0 });
            return Ok(name);
        }
        let kind = match (PartKind::new(kind), extension::find_node(kind)) {
            (Some(k), _) => k,
            (None, Some(e)) => PartKind::Extension { extension: kind.to_owned(), inputs: e.about.inputs.iter().map(|i| (i.name.clone(), if ["hz", "velocity", "gate", "input"].contains(&i.name.as_str()) { Formula::from(i.name.as_str()) } else { Formula::Number(i.value) })).collect() },
            _ => return fail(format!("There is no node \"{kind}\". There are {}, and extensions: {}", SORTS.iter().map(|s| s.key).filter(|k| *k != "extension").collect::<Vec<_>>().join(", "), extension::all().iter().map(|e| e.about.name.clone()).collect::<Vec<_>>().join(", "))),
        };
        self.parts.push(Part { name: name.clone(), kind });
        Ok(name)
    }
    /// Changes one thing of a node, by the name it has in files: an input, or a setting such as `shape`.
    pub fn set(&mut self, name: &str, what: &str, to: &Value) -> Result<()> {
        if let Some(k) = self.knobs.iter_mut().find(|k| k.name == name) {
            let Some(x) = to.as_f64().map(|x| x as f32) else { return fail(format!("{what} of a knob needs a number")) };
            match what { "value" => k.value = x, "low" => k.low = x, "high" => k.high = x, _ => return fail(format!("A knob has value, low and high, but no \"{what}\"")) }
            k.value = k.value.clamp(k.low.min(k.high), k.high);
            return Ok(());
        }
        let formula = || match to { Value::Number(x) => Some(Formula::Number(x.as_f64()? as f32)), Value::String(t) => Some(Formula::read(t)), _ => None };
        if name == OUT && let Some(which) = what.strip_prefix("room") {
            let Some(x) = to.as_f64().map(|x| x as f32) else { return fail("The room needs numbers") };
            let mut r = self.room.unwrap_or(crate::patch::Room { amount: 0.0, ..Default::default() });
            match which { "" => r.amount = x, "_seconds" => r.seconds = x, "_soft" => r.soft = x, _ => return fail("There are room, room_seconds and room_soft") }
            let r = r.fit();
            self.room = (r.amount > 0.0).then_some(r);
            return Ok(());
        }
        if name == OUT { return match formula() { Some(f) => self.set_formula(OUT, what, f), None => fail("Give a number or a formula") } }
        let i = self.spot(name)?;
        if self.parts[i].kind.sockets().iter().any(|s| s.name == what) {
            let Some(f) = formula() else { return fail(format!("{what} needs a number or a formula")) };
            return self.set_formula(name, what, f);
        }
        let mut v = serde_json::to_value(&self.parts[i]).map_err(|e| Error(e.to_string()))?;
        let known: Vec<String> = v.as_object().map(|o| o.keys().filter(|k| !["name", "part", "extension", "inputs"].contains(&k.as_str())).cloned().collect()).unwrap_or_default();
        if !known.iter().any(|k| k == what) && !(what == "file" && self.parts[i].kind.key() == "table") { return fail(format!("{name} has no \"{what}\". It has: {}", known.join(", "))) }
        v[what] = to.clone();
        self.parts[i] = serde_json::from_value(v).map_err(|e| Error(format!("{what} of {name} cannot be {to}: {e}")))?;
        Ok(())
    }

    /// Places for all nodes, by name. `size` tells how large each is drawn. Nodes with a place of their own keep it.
    pub fn arrange(&self, size: impl Fn(&str) -> [f32; 2]) -> BTreeMap<String, [f32; 2]> {
        const GAP: [f32; 2] = [64.0, 22.0];
        const HIGHEST: f32 = 760.0;
        // Each node stands to the right of all it needs.
        let wires: Vec<(String, String)> = self.wires().into_iter().map(|w| (owner(&w.from).to_owned(), w.to)).collect();
        let names: Vec<&str> = std::iter::once(SOURCE).chain(self.nodes()).chain([OUT]).collect();
        let mut column: HashMap<&str, usize> = names.iter().map(|n| (*n, usize::from(*n != SOURCE && !self.knobs.iter().any(|k| k.name == *n)))).collect();
        for _ in 0..names.len() {
            let mut still = true;
            for (a, b) in &wires {
                let (Some(&x), Some(&y)) = (column.get(a.as_str()), column.get(b.as_str())) else { continue };
                if y <= x && x < names.len() { column.insert(names[names.iter().position(|n| n == b).unwrap_or(0)], x + 1); still = false; }
            }
            if still { break }
        }
        let last = names.iter().filter(|n| **n != OUT).map(|n| column[n]).max().unwrap_or(0) + 1;
        column.insert(OUT, last);
        // Knobs stand close to what they turn.
        for k in &self.knobs {
            if let Some(c) = wires.iter().filter(|w| w.0 == k.name).filter_map(|w| column.get(w.1.as_str())).min() { let c = c.saturating_sub(1); column.insert(names[names.iter().position(|n| *n == k.name).unwrap_or(0)], c); }
        }
        let mut rows: Vec<Vec<&str>> = vec![vec![]; last + 1];
        for n in &names { rows[column[n]].push(n) }
        // Neighbours of the same height cross fewer wires.
        let mut height: HashMap<&str, f32> = HashMap::new();
        for pass in 0..6 {
            let order: Vec<usize> = if pass % 2 == 0 { (0..rows.len()).collect() } else { (0..rows.len()).rev().collect() };
            for c in order {
                let want = |n: &str| {
                    let near: Vec<f32> = wires.iter().filter_map(|(a, b)| if a == n { height.get(b.as_str()) } else if b == n { height.get(a.as_str()) } else { None }).copied().collect();
                    if near.is_empty() { height.get(n).copied().unwrap_or(0.0) } else { near.iter().sum::<f32>() / near.len() as f32 }
                };
                let mut row: Vec<(f32, &str)> = rows[c].iter().map(|n| (want(n), *n)).collect();
                row.sort_by(|a, b| a.0.total_cmp(&b.0));
                let all: f32 = row.iter().map(|r| size(r.1)[1] + GAP[1]).sum();
                let middle = row.iter().map(|r| r.0).sum::<f32>() / row.len().max(1) as f32;
                let mut y = middle - all / 2.0;
                for (_, n) in &row { let h = size(n)[1]; height.insert(n, y + h / 2.0); y += h + GAP[1] }
                rows[c] = row.into_iter().map(|r| r.1).collect();
            }
        }
        let mut out = BTreeMap::new();
        let mut x = 0.0;
        for row in &rows {
            let all: f32 = row.iter().map(|n| size(n)[1] + GAP[1]).sum();
            if all <= HIGHEST {
                for n in row { out.insert((*n).to_owned(), [x, height.get(n).copied().unwrap_or(0.0) - size(n)[1] / 2.0]); }
                if let Some(w) = row.iter().map(|n| size(n)[0]).reduce(f32::max) { x += w + GAP[0] }
                continue;
            }
            // Too many for one column: several side by side, each around the same middle.
            let middle = row.iter().filter_map(|n| height.get(n)).sum::<f32>() / row.len() as f32;
            let part = all / (all / HIGHEST).ceil();
            let mut parts: Vec<Vec<&str>> = vec![vec![]];
            let mut full = 0.0;
            for n in row {
                if full >= part { parts.push(vec![]); full = 0.0 }
                parts.last_mut().unwrap_or(&mut vec![]).push(n);
                full += size(n)[1] + GAP[1];
            }
            for l in parts {
                let mut y = middle - l.iter().map(|n| size(n)[1] + GAP[1]).sum::<f32>() / 2.0;
                for n in &l { out.insert((*n).to_owned(), [x, y]); y += size(n)[1] + GAP[1] }
                x += l.iter().map(|n| size(n)[0]).fold(0.0, f32::max) + GAP[0] * 0.7;
            }
            x += GAP[0] * 0.3;
        }
        let top = out.values().map(|p| p[1]).fold(f32::INFINITY, f32::min);
        for p in out.values_mut() { p[1] = (p[1] - top).round() }
        let kept: Vec<String> = names.iter().filter(|n| self.places.contains_key(**n)).map(|n| (*n).to_owned()).collect();
        if kept.is_empty() { return out }
        for n in &kept { out.insert(n.clone(), self.places[n]); }
        // The others go where they would be, or below what is there.
        let mut done = kept;
        for n in names.iter().filter(|n| !self.places.contains_key(**n)) {
            let s = size(n);
            let mut at = out[*n];
            while let Some(o) = done.iter().find(|o| { let (p, q) = (out[*o], size(o)); at[0] < p[0] + q[0] + 8.0 && p[0] < at[0] + s[0] + 8.0 && at[1] < p[1] + q[1] + 8.0 && p[1] < at[1] + s[1] + 8.0 }) { at[1] = out[o][1] + size(o)[1] + GAP[1] }
            out.insert((*n).to_owned(), at);
            done.push((*n).to_owned());
        }
        out
    }
}

impl crate::Synth {
    /// The same sound as nodes, to go on from.
    pub fn nodes(&self, name: &str) -> Patch {
        let part = |name: &str, kind| Part { name: name.into(), kind };
        let text = |t: String| Formula::Text(t);
        let knob = |name: &str, value: f32, low, high: f32| Knob { name: name.into(), value: value.clamp(low, high), low, high };
        let stack = |shape, hz| PartKind::Stack { shape, hz, voices: self.voices.clamp(1, 8), spread: Formula::Number(self.detune / 2.0), width: Formula::Number(0.6) };
        let mut p = Patch { name: name.to_owned(), voices: 24, ..Default::default() };
        p.knobs = vec![knob("cut", self.cutoff_hz, 30.0, 20000.0), knob("movement", self.filter_octaves, -6.0, 6.0)];
        p.parts = vec![part("first", stack(self.wave, "hz".into()))];
        let two = self.blend > 0.0;
        if two {
            p.knobs.push(knob("blend", self.blend, 0.0, 1.0));
            p.parts.push(part("second", stack(self.second_wave, if self.second_pitch == 0.0 { "hz".into() } else { text(format!("hz * up({} / 12)", self.second_pitch)) })));
        }
        if self.noise > 0.0 { p.parts.push(part("hiss", PartKind::Noise)) }
        p.parts.push(part("opening", PartKind::Envelope(self.filter.into())));
        p.parts.push(part("loudness", PartKind::Envelope(self.amp.into())));
        // Brighter when played harder, and a little brighter for higher notes.
        p.parts.push(part("bright", PartKind::Value { value: "cut * up(movement * opening * (0.4 + 0.6 * velocity) + (pitch - 60) / 36)".into() }));
        for side in ["left", "right"] {
            let mut input = if two { format!("mix(first.{side}, second.{side}, blend)") } else { format!("first.{side}") };
            if self.noise > 0.0 { input += &format!(" + hiss * {}", self.noise) }
            p.parts.push(part(&format!("filter_{side}"), PartKind::Filter { shape: Default::default(), input: Formula::from(input.as_str()), hz: "bright".into(), resonance: Formula::Number(self.resonance) }));
        }
        p.out = "filter_left * loudness * velocity".into();
        p.right = Some("filter_right * loudness * velocity".into());
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_synth_can_become_nodes() {
        for s in [crate::Synth::default(), crate::Synth { blend: 0.5, noise: 0.2, second_pitch: 7.0, ..Default::default() }] {
            let p = s.nodes("Lead");
            p.program(false).unwrap();
            assert!(p.wires().iter().any(|w| w.from == "loudness" && w.to == OUT));
        }
    }

    #[test]
    fn nodes_can_be_copied_within_a_patch_and_into_others() {
        let mut p = Patch::default();
        for (kind, name) in [("knob", "depth"), ("wave", "sway"), ("wave", "sway2"), ("filter", "soft")] { p.add(kind, Some(name)).unwrap(); }
        p.set_formula("sway2", "hz", "hz * 2 + sway * depth".into()).unwrap();
        p.set_formula("soft", "input", "sway2".into()).unwrap();
        let some: Vec<String> = ["sway", "sway2"].map(str::to_owned).into();
        let piece = p.piece(&some);
        // At home, what feeds them from outside still does. The names do not get mixed up.
        let names = p.insert(&piece, [0.0; 2], true, false);
        assert_eq!((names["sway"].as_str(), names["sway2"].as_str()), ("sway3", "sway22"));
        assert_eq!(p.formula("sway22", "hz").unwrap().text(), "hz * 2 + sway3 * depth");
        p.program(false).unwrap();
        // Elsewhere a node of the same name is another one.
        let mut q = Patch::default();
        q.add("knob", Some("depth")).unwrap();
        q.insert(&piece, [0.0; 2], false, false);
        assert_eq!(q.formula("sway2", "hz").unwrap().text(), "hz * 2 + sway");
        q.program(false).unwrap();
        // An effect knows no note.
        let mut e = Patch::default();
        e.insert(&piece, [0.0; 2], false, true);
        assert_eq!(e.formula("sway2", "hz").unwrap().text(), "2 + sway");
        e.program(true).unwrap();
    }
    #[test]
    fn a_patch_can_be_built_node_by_node() {
        let mut p = Patch::default();
        let stack = p.add("stack", Some("saws")).unwrap();
        let env = p.add("envelope", None).unwrap();
        let cut = p.add("knob", Some("cut")).unwrap();
        p.connect(&stack, OUT, "left", Join::Instead).unwrap();
        assert_eq!((p.out.text(), p.right.clone().unwrap().text()), ("saws.left".into(), "saws.right".into()));
        p.connect(&env, OUT, "left", Join::Multiply).unwrap();
        assert_eq!(p.right.clone().unwrap().text(), "saws.right * envelope");
        let f = p.add("filter", None).unwrap();
        p.connect("saws.left", &f, "input", Join::Instead).unwrap();
        p.connect(&cut, &f, "hz", Join::Multiply).unwrap();
        assert_eq!(p.formula(&f, "hz").unwrap().text(), "1200 * cut");
        p.set(&f, "shape", &json!("high")).unwrap();
        p.set("cut", "high", &json!(4)).unwrap();
        assert!(p.set(&f, "shape", &json!("sideways")).is_err() && p.set(&f, "size", &json!(1)).unwrap_err().0.contains("resonance"));
        p.program(false).unwrap();
        let places = p.arrange(|_| [150.0, 90.0]);
        assert_eq!(places.len(), 6);
        assert!(places[&f][0] > places["saws"][0] && places[OUT][0] > places[&f][0]);
        // Nothing stands on something else.
        let all: Vec<_> = places.values().collect();
        for (i, a) in all.iter().enumerate() { for b in &all[..i] { assert!((a[0] - b[0]).abs() >= 150.0 || (a[1] - b[1]).abs() >= 90.0, "{places:?}") } }
        p.rename("saws", "wide").unwrap();
        assert_eq!(p.out.text(), "wide.left * envelope");
        p.remove("wide").unwrap();
        assert_eq!((p.out.text(), p.right.clone(), p.formula(&f, "input")), ("envelope".into(), None, Some(Formula::Number(0.0))));
        p.cut("cut", &f, "hz").unwrap();
        assert_eq!(p.formula(&f, "hz"), Some(Formula::Number(1200.0)));
        assert!(p.connect(&f, &f, "input", Join::Instead).is_ok() && p.program(false).is_err());
        // Every kind can be made, is understood again, and gives its inputs a home.
        for s in SORTS.iter().filter(|s| s.key != "extension") {
            let mut p = Patch::default();
            let n = p.add(s.key, None).unwrap();
            assert_eq!(serde_json::from_value::<Patch>(serde_json::to_value(&p).unwrap()).unwrap(), p, "{}", s.key);
            p.program(s.key == "delay").unwrap();
            for x in p.parts.first().map(|p| p.kind.sockets()).unwrap_or_default() { p.connect("time", &n, &x.name, Join::Instead).unwrap() }
        }
    }
}
