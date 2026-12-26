//! Neural networks as tools: small programs that others have trained, such as one that hears notes. None comes with Kanade.
//! They are fetched when somebody wants them, and lie in one folder each: the model (ONNX), and a script that says how to
//! feed it with sound and what comes back. The model is only data, and the script can reach nothing but the model and the sound.

use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use kanade_core::{Author, Bend, Clock, Content, Error, Id, Instrument, Note, Result, SongId, Source, fail};
use kanade_engine::render::Stereo;
use rten::{Model as Net, RunOptions, ThreadPool, Value as Tensor_, ValueOrView};
use rten_tensor::prelude::*;
use rten_tensor::Tensor;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::script::{self, Script};
use crate::{Studio, jobs};

/// The largest file that is fetched.
const MOST: u64 = 2 << 30;

/// A file of a model, and what it must be.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub name: String,
    pub url: String,
    /// SHA-256, in small letters.
    #[serde(default)]
    pub sum: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Model {
    pub name: String,
    pub about: String,
    pub author: String,
    pub licence: String,
    /// Where one can read about it.
    #[serde(default)]
    pub home: String,
    pub files: Vec<File>,
    #[serde(skip)]
    pub script: String,
    #[serde(skip)]
    pub installed: bool,
    /// Kanade knows it, so nobody has to say what it is.
    #[serde(skip)]
    pub known: bool,
}

/// What a model has found.
#[derive(Debug, Clone, Default)]
pub struct Found {
    /// In seconds from the beginning of the sound.
    pub notes: Vec<Heard>,
    /// Sounds it has made, with their rates.
    pub sounds: Vec<(String, Stereo, u32)>,
    /// Everything else its script returned.
    pub rest: Map<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Heard {
    pub start: f64,
    pub length: f64,
    pub pitch: f64,
    /// 0 to 1.
    pub strength: f64,
    pub from: f32,
    /// Seconds.
    pub slide: f64,
    /// Hundredths of a semitone.
    pub vibrato: f32,
    pub speed: f32,
}

/// Those that Kanade knows how to feed. The addresses name one state of their pages, so that they cannot change.
fn known() -> Vec<Model> {
    let model = |name: &str, about: &str, author: &str, licence: &str, home: &str, files: &[(&str, &str, &str, u64)], script: &str| Model {
        name: name.into(), about: about.into(), author: author.into(), licence: licence.into(), home: home.into(), script: script.into(), installed: false, known: true,
        files: files.iter().map(|(name, url, sum, size)| File { name: (*name).into(), url: (*url).into(), sum: (*sum).into(), size: *size }).collect(),
    };
    vec![
        model("basic-pitch", "Hears the notes in any sound, such as a hummed tune, with slides and vibrato", "Spotify", "Apache-2.0", "https://github.com/spotify/basic-pitch", &[
            ("model.onnx", "https://raw.githubusercontent.com/spotify/basic-pitch/dfb20ef559dff1792e11e022f3f0c7008c1dee6d/basic_pitch/saved_models/icassp_2022/nmp.onnx", "2c3c1d144bfa61ad236e92e169c13535c880469a12a047d4e73451f2c059a0ec", 230_444),
        ], include_str!("../models/basic-pitch.luau")),
        model("beat-this", "Finds the beats, the bars and the tempo of a piece", "Foscarin, Schl\u{fc}ter and Widmer, JKU Linz", "MIT", "https://github.com/CPJKU/beat_this", &[
            ("logmel.onnx", "https://huggingface.co/tuneperfect/beat-this-onnx/resolve/93b53ffd41d7c69044b658a298b12278318c614d/logmel.onnx", "161bf43d3c258a3f5e98c609721dca6d259b8c75404a56c4c135ddd36dcdd8ad", 4_469_774),
            ("beat_this.onnx", "https://huggingface.co/tuneperfect/beat-this-onnx/resolve/93b53ffd41d7c69044b658a298b12278318c614d/beat_this.onnx", "926847099887de0d577509824846c89797b02fb28e35fc004c3add149c465891", 81_935_641),
        ], include_str!("../models/beat-this.luau")),
        model("demucs", "Takes a finished piece apart into drums, bass, voice and the rest", "Meta", "MIT", "https://github.com/facebookresearch/demucs", &[
            ("model.onnx", "https://huggingface.co/smank/htdemucs-onnx/resolve/fb1fd25aa6260c253d86bbb4aa26b73aebc79f10/htdemucs.onnx", "d2b401f322558cd57d67a752ed7be3fa55178a0626011eda8ac7bb74e17280c0", 304_321_552),
        ], include_str!("../models/demucs.luau")),
    ]
}

fn named(name: &str) -> Result<()> {
    if !name.is_empty() && name.len() <= 40 && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') && !name.starts_with('-') { Ok(()) }
    else { fail("Name a model with small letters, digits and -, such as basic-pitch") }
}

/// Fetches a file, checks it, and only then gives it its name.
fn fetch(f: &File, to: &Path, share: (f32, f32)) -> Result<File> {
    if !f.url.starts_with("https://") { return fail(format!("{} is no safe address. It must begin with https://", f.url)) }
    let no = |e: &dyn std::fmt::Display| Error(format!("{} cannot be fetched: {e}", f.url));
    let agent = ureq::Agent::new_with_config(ureq::Agent::config_builder().https_only(true).timeout_connect(Some(std::time::Duration::from_secs(20))).user_agent("kanade").build());
    let mut r = agent.get(&f.url).call().map_err(|e| no(&e))?;
    let whole = r.body().content_length().unwrap_or(f.size);
    if whole > MOST { return fail(format!("{} is larger than 2 GB", f.name)) }
    let part = to.with_extension("part");
    let mut go = || -> Result<File> {
        let mut body = r.body_mut().with_config().limit(MOST).reader();
        let mut out = std::fs::File::create(&part)?;
        let (mut sum, mut size, mut data) = (Sha256::new(), 0u64, vec![0u8; 1 << 16]);
        loop {
            let n = body.read(&mut data).map_err(|e| no(&e))?;
            if n == 0 { break }
            sum.update(&data[..n]);
            out.write_all(&data[..n])?;
            size += n as u64;
            if !jobs::tell(share.0 + share.1 * (size as f32 / whole.max(1) as f32).min(1.0)) { return fail("Stopped") }
        }
        drop(out);
        let sum: String = sum.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if !f.sum.is_empty() && !f.sum.eq_ignore_ascii_case(&sum) { return fail(format!("{} is not the file it should be: its SHA-256 is {sum}, not {}. It was not kept", f.url, f.sum)) }
        std::fs::rename(&part, to)?;
        Ok(File { sum, size, ..f.clone() })
    };
    let done = go();
    if done.is_err() { let _ = std::fs::remove_file(&part); }
    done
}

fn open(file: &Path) -> Result<Net> {
    Net::load_file(file).map_err(|e| Error(format!("{} is no model that Kanade can run: {e}", file.file_name().unwrap_or_default().to_string_lossy())))
}

/// What goes in and out, for whoever writes a script for it.
fn ends(net: &Net) -> String {
    let say = |ids: &[rten::NodeId]| ids.iter().filter_map(|i| net.node_info(*i)).map(|n| {
        let shape = n.shape().map_or("?".into(), |s| s.iter().map(|d| match d { rten::Dimension::Fixed(n) => n.to_string(), rten::Dimension::Symbolic(s) => s.clone() }).collect::<Vec<_>>().join(" x "));
        format!("{} ({shape})", n.name().unwrap_or("?"))
    }).collect::<Vec<_>>().join(", ");
    format!("in: {}; out: {}", say(net.input_ids()), say(net.output_ids()))
}

impl Studio {
    /// All that are known or installed.
    pub fn models(&self) -> Vec<Model> {
        let mut all = known();
        for d in std::fs::read_dir(&self.models).into_iter().flatten().flatten().map(|d| d.path()) {
            let Some(mut m) = std::fs::read(d.join("about.json")).ok().and_then(|t| serde_json::from_slice::<Model>(&t).ok()) else { continue };
            if d.file_name().is_none_or(|n| n.to_string_lossy() != m.name) || m.files.iter().any(|f| !d.join(&f.name).is_file()) { continue }
            m.installed = true;
            match all.iter_mut().find(|k| k.name == m.name) {
                // Scripts of known models get better with Kanade.
                Some(k) => *k = Model { script: std::mem::take(&mut k.script), known: true, ..m },
                None => { m.script = std::fs::read_to_string(d.join("run.luau")).unwrap_or_default(); all.push(m) }
            }
        }
        all
    }
    pub fn model(&self, name: &str) -> Result<Model> {
        let all = self.models();
        all.iter().find(|m| m.name.eq_ignore_ascii_case(name.trim())).cloned().ok_or_else(|| Error(format!("There is no model \"{name}\". There are: {}", all.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", "))))
    }

    /// Fetches a model. One that Kanade does not know needs its files, a licence and a script. Returns it, and what goes in and out.
    pub fn install_model(&self, m: Model, by: &Author) -> Result<(Model, String)> {
        if *by != Author::User && self.settings.get().no_installs { return fail("The user has turned off that assistants install models, under Settings. Ask them") }
        named(&m.name)?;
        let own = known().iter().any(|k| k.name == m.name);
        if own && !m.known { return fail(format!("Kanade knows a model called {} already. Choose another name", m.name)) }
        if m.files.is_empty() || m.files.len() > 8 { return fail("A model needs 1 to 8 files") }
        for f in &m.files {
            let plain = !f.name.is_empty() && f.name.len() <= 60 && f.name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !f.name.starts_with('.');
            if !plain || !(f.name.ends_with(".onnx") || f.name.ends_with(".json") || f.name.ends_with(".txt") || f.name.ends_with(".onnx.data") || f.name.ends_with(".onnx_data")) { return fail(format!("\"{}\" is no file of a model. They end in .onnx, or .json and .txt for lists it needs", f.name)) }
        }
        if m.licence.trim().is_empty() { return fail("Say under which licence the model is. If nobody says so, it is not free to use") }
        if !m.script.trim().is_empty() { script::correct(&m.name, &m.script)? }
        // Put together beside its place, so that half a model is never found.
        let (new, place) = (self.models.join(format!("{}.new", m.name)), self.models.join(&m.name));
        let _ = std::fs::remove_dir_all(&new);
        std::fs::create_dir_all(&new)?;
        let go = || -> Result<(Model, String)> {
            let n = m.files.len() as f32;
            let files = m.files.iter().enumerate().map(|(i, f)| fetch(f, &new.join(&f.name), (i as f32 / n, 1.0 / n))).collect::<Result<Vec<_>>>()?;
            let inside = files.iter().filter(|f| f.name.ends_with(".onnx")).map(|f| Ok(format!("{}: {}", f.name, ends(&open(&new.join(&f.name))?)))).collect::<Result<Vec<_>>>()?.join("\n");
            if inside.is_empty() { return fail("None of its files is a model (.onnx)") }
            let done = Model { files, installed: true, ..m.clone() };
            std::fs::write(new.join("about.json"), serde_json::to_vec_pretty(&done).map_err(|e| Error(e.to_string()))?)?;
            std::fs::write(new.join("run.luau"), &done.script)?;
            if place.exists() { std::fs::remove_dir_all(&place)? }
            std::fs::rename(&new, &place)?;
            Ok((done, inside))
        };
        let done = go();
        if done.is_err() { let _ = std::fs::remove_dir_all(&new); }
        done
    }
    /// Gives an installed model of one's own another script.
    pub fn set_model_script(&self, name: &str, text: &str) -> Result<()> {
        let m = self.model(name)?;
        if m.known { return fail(format!("The script of {} comes with Kanade", m.name)) }
        script::correct(&m.name, text)?;
        Ok(std::fs::write(self.models.join(&m.name).join("run.luau"), text)?)
    }
    pub fn remove_model(&self, name: &str) -> Result<()> {
        let m = self.model(name)?;
        if !m.installed { return fail(format!("{} is not installed", m.name)) }
        Ok(std::fs::remove_dir_all(self.models.join(&m.name))?)
    }

    /// Lets a model work on a sound.
    pub fn run_model(&self, name: &str, sound: Stereo, rate: u32, args: &Map<String, Value>) -> Result<Found> {
        let m = self.model(name)?;
        if !m.installed { return fail(format!("{} is not installed yet", m.name)) }
        if m.script.trim().is_empty() { return fail(format!("{} has no script yet that says how to feed it", m.name)) }
        let dir = self.models.join(&m.name);
        let nets = m.files.iter().filter(|f| f.name.ends_with(".onnx")).map(|f| Ok((f.name.clone(), open(&dir.join(&f.name))?))).collect::<Result<Vec<_>>>()?;
        let runner = Runner { nets, dir, pool: Arc::new(ThreadPool::with_num_threads(self.settings.get().cores())) };
        // What is not said is as the script wants it.
        let s = Script::new(&m.name, &m.script, true);
        if let Some(k) = args.keys().find(|k| !s.args.iter().any(|a| a.name == **k)) { return fail(format!("{} knows no \"{k}\". There are: {}", m.name, s.args.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "))) }
        let mut all: Map<String, Value> = s.args.into_iter().map(|a| (a.name, a.value)).collect();
        all.extend(args.clone());
        let (value, sounds) = script::with_model(&m.name, &m.script, all, sound, rate, runner)?;
        let mut rest = match value { Value::Object(o) => o, Value::Null => Map::new(), v => Map::from_iter([("found".to_owned(), v)]) };
        let notes = match rest.remove("notes") {
            None => vec![],
            Some(v) => serde_json::from_value::<Vec<Heard>>(v).map_err(|e| Error(format!("The notes that {} gives cannot be read: {e}", m.name)))?,
        };
        let notes = notes.into_iter().filter(|n| n.start >= 0.0 && n.length > 0.0 && (0.0..=127.0).contains(&n.pitch) && (n.start + n.length).is_finite()).collect();
        Ok(Found { notes, sounds, rest })
    }
}

impl Studio {
    /// Writes what a model has heard on a track, as a new pattern. Returns its number and how many notes it has.
    pub fn write_heard(&self, song: SongId, by: &Author, track: Id, l: &[Heard], name: &str, at: f64, grid: Option<f64>) -> Result<(Id, usize)> {
        self.edit(song, by, "Write what was heard", |p| {
            let notes = written(l, &Clock::new(&p.tempo), at, grid);
            // Whole beats of four, so that it can be repeated.
            let length = (notes.iter().map(Note::end).fold(0.0, f64::max) / 4.0).ceil().max(1.0) * 4.0;
            let id = p.add_pattern(&p.free_name(&format!("Heard by {name}")), length);
            let count = notes.len();
            p.pattern_mut(id)?.notes = notes;
            p.add_clip(track, at, length, Content::Pattern { pattern: id })?;
            Ok((id, count))
        })
    }
    /// Writes down the notes of a recording that lies in the song, on a new track below its own. `one`: only one note at a time.
    pub fn write_down(&self, song: SongId, by: &Author, clip: Id, one: bool) -> Result<usize> {
        const EAR: &str = "basic-pitch";
        let p = self.song(song)?.project();
        let c = p.clip(clip)?.clone();
        let Content::Audio { path, semitones, reverse, .. } = &c.content else { return fail("That is no recording") };
        let x = kanade_engine::Sample::read(path)?;
        // The stretch of the file that is heard. Higher also plays faster.
        let (clock, pace) = (p.clock(), 2f64.powf(*semitones as f64 / 12.0));
        let at = |beats: f64| (((clock.seconds(c.start + beats) - clock.seconds(c.start)) * pace * x.rate as f64) as usize).min(x.len());
        let (i, j) = (at(c.offset), at(c.offset + c.length));
        if j <= i { return fail("Nothing of it is heard") }
        let cut = |side: &[f32]| if *reverse { side.iter().rev().skip(i).take(j - i).copied().collect() } else { side[i..j].to_vec() };
        let rate = (x.rate as f64 * pace).round() as u32;
        let found = self.run_model(EAR, [cut(&x.left), cut(&x.right)], rate, &Map::from_iter([("one".to_owned(), one.into())]))?;
        if found.notes.is_empty() { return fail("No notes were found in it") }
        let track = self.edit(song, by, "Add a track", |p| {
            let id = p.add_track(&p.free_track_name(&format!("{} notes", p.track(c.track)?.name)), Source::Instrument(Arc::new(Instrument::Synth(Default::default()))));
            Ok(id)
        })?;
        Ok(self.write_heard(song, by, track, &found.notes, EAR, c.start, None)?.1)
    }
    /// Keeps a sound that a model has made, beside the recordings.
    pub fn keep_made(&self, model: &str, name: &str, x: &Stereo, rate: u32) -> Result<PathBuf> {
        let dir = self.recordings.join("made");
        std::fs::create_dir_all(&dir)?;
        let name = crate::export::safe(&format!("{name} ({model})"));
        let file = (1..).map(|n| dir.join(if n == 1 { format!("{name}.wav") } else { format!("{name} {n}.wav") })).find(|f| !f.exists()).ok_or_else(|| Error("No free name".into()))?;
        kanade_export::write(&file, x, rate, kanade_export::Format::Wav { bits: 32 }, false)?;
        Ok(file)
    }
}

/// The networks of one model.
pub(crate) struct Runner {
    nets: Vec<(String, Net)>,
    pub dir: PathBuf,
    pool: Arc<ThreadPool>,
}

/// Numbers in rows, as the script gives and gets them. `whole` ones are integers for the model.
pub(crate) struct Block {
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
    pub whole: bool,
}

impl Runner {
    pub fn run(&self, file: Option<&str>, given: Vec<Block>) -> Result<Vec<Block>> {
        let net = match file { None => self.nets.first(), Some(f) => self.nets.iter().find(|n| n.0 == f) }.ok_or_else(|| Error(format!("The model has no file \"{}\"", file.unwrap_or(""))))?;
        let net = &net.1;
        if given.len() != net.input_ids().len() { return fail(format!("The model wants {} inputs and got {}: {}", net.input_ids().len(), given.len(), ends(net))) }
        let inputs = net.input_ids().iter().zip(given).map(|(id, b)| {
            if b.shape.iter().product::<usize>() != b.data.len() { return fail(format!("A shape of {:?} does not fit {} numbers", b.shape, b.data.len())) }
            let v: ValueOrView = if b.whole { Tensor_::from(Tensor::from_data(&b.shape, b.data.iter().map(|x| *x as i32).collect::<Vec<_>>())).into() } else { Tensor_::from(Tensor::from_data(&b.shape, b.data)).into() };
            Ok((*id, v))
        }).collect::<Result<Vec<_>>>()?;
        let out = net.run(inputs, net.output_ids(), Some(RunOptions::default().with_thread_pool(Some(self.pool.clone())))).map_err(|e| Error(format!("The model failed: {e}")))?;
        out.into_iter().map(|v| {
            let shape = v.shape().to_vec();
            let data = match v { Tensor_::FloatTensor(t) => t.to_vec(), Tensor_::Int32Tensor(t) => t.to_vec().into_iter().map(|x| x as f32).collect(), _ => return fail("The model gives numbers of a kind Kanade cannot read") };
            Ok(Block { shape, data, whole: false })
        }).collect()
    }
}

/// Another number of samples a second, without mirrored tones.
pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() { return x.to_vec() }
    let step = from as f64 / to as f64;
    // As narrow as the lower of the two rates allows.
    let cut = (to as f64 / from as f64).min(1.0) * 0.96;
    let half = (24.0 / cut).ceil() as isize;
    // The curve is read from a table, 512 places between two samples.
    let table: Vec<f32> = (0..=(half as usize + 1) * 512).map(|i| {
        let d = i as f64 / 512.0;
        let w = 0.5 + 0.5 * (std::f64::consts::PI * (d / (half as f64 + 1.0)).min(1.0)).cos();
        let s = if d == 0.0 { 1.0 } else { (std::f64::consts::PI * d * cut).sin() / (std::f64::consts::PI * d * cut) };
        (s * w * cut) as f32
    }).collect();
    (0..(x.len() as f64 / step).ceil() as usize).map(|i| {
        let at = i as f64 * step;
        let k = at.floor() as isize;
        ((k - half).max(0)..=(k + half).min(x.len() as isize - 1)).map(|j| x[j as usize] * table[((at - j as f64).abs() * 512.0).round() as usize]).sum()
    }).collect()
}

/// What was heard as notes of a song. `at` is the beat where the sound begins; notes begin on multiples of `grid` beats, if given.
pub fn written(l: &[Heard], tempo: &Clock, at: f64, grid: Option<f64>) -> Vec<Note> {
    let zero = tempo.seconds(at);
    let mut out: Vec<Note> = l.iter().map(|h| {
        let (a, b) = (tempo.beat(zero + h.start) - at, tempo.beat(zero + h.start + h.length) - at);
        let snap = |x: f64| grid.map_or(x, |g| (x / g).round() * g);
        let start = snap(a);
        let pace = (b - a) / h.length;
        let mut n = Note::new(start, (snap(b) - start).max(grid.unwrap_or(0.05)), h.pitch.round() as u8, (h.strength * 127.0).clamp(1.0, 127.0) as u8);
        n.bend = Bend { from: h.from.clamp(-12.0, 12.0), slide: (h.slide * pace) as f32, vibrato: h.vibrato.clamp(0.0, 200.0), speed: h.speed.max(0.0), ..Default::default() };
        n
    }).collect();
    out.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    out.dedup_by(|b, a| a.start == b.start && a.pitch == b.pitch);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_change_without_mirrors() {
        let tone = |hz: f32, rate: u32| -> Vec<f32> { (0..rate).map(|i| (i as f32 * hz / rate as f32 * std::f32::consts::TAU).sin()).collect() };
        let loud = |x: &[f32]| (x[2000..x.len() - 2000].iter().map(|v| v * v).sum::<f32>() / (x.len() - 4000) as f32).sqrt();
        let y = resample(&tone(1000.0, 48000), 48000, 22050);
        assert_eq!(y.len(), 22050);
        let want = tone(1000.0, 22050);
        assert!(y[2000..20000].iter().zip(&want[2000..20000]).all(|(a, b)| (a - b).abs() < 0.01));
        // Too high for the lower rate: it must vanish and not come back as another tone.
        assert!(loud(&resample(&tone(15000.0, 48000), 48000, 22050)) < 0.005);
        assert!((loud(&resample(&tone(5000.0, 22050), 22050, 48000)) - 0.707).abs() < 0.01);
    }

    #[test]
    fn names_and_addresses_are_checked() {
        assert!(named("basic-pitch").is_ok() && named("../x").is_err() && named("").is_err() && named("Big").is_err());
        let f = File { name: "a.onnx".into(), url: "http://example.org/a.onnx".into(), sum: String::new(), size: 0 };
        assert!(fetch(&f, Path::new("nowhere"), (0.0, 1.0)).unwrap_err().0.contains("https"));
    }
}
