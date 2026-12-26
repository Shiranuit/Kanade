//! A list of free instruments and effects as plugins, with their newest versions for Windows.

use kanade_extension::*;

struct Entry {
    name: &'static str,
    at: &'static str,
    licence: &'static str,
    /// Words that the right file has in its name, and one it must not have.
    file: (&'static [&'static str], &'static str),
    about: &'static str,
}
const fn entry(name: &'static str, at: &'static str, licence: &'static str, file: &'static [&'static str], not: &'static str, about: &'static str) -> Entry {
    Entry { name, at, licence, file: (file, not), about }
}

const LIST: [Entry; 11] = [
    entry("Surge XT", "surge-synthesizer/surge", "GPL-3.0", &["win64", "setup.exe"], "arm", "A large synthesizer with thousands of sounds, for nearly everything"),
    entry("OB-Xf", "surge-synthesizer/OB-Xf", "GPL-3.0", &["Windows", ".zip"], "arm", "Warm pads and brass like a synthesizer of the eighties"),
    entry("Dexed", "asb2m10/dexed", "GPL-3.0", &["win.zip"], "arm", "Bells, electric pianos and glassy sounds like a DX7"),
    entry("Six Sines", "baconpaul/six-sines", "MIT", &["Windows", ".zip"], "arm", "Six pure tones that bend each other: bells, basses, metal"),
    entry("Odin 2", "TheWaveWarden/odin2", "GPL-3.0", &["Win", ".exe"], "arm", "A synthesizer with many kinds of filters and waves"),
    entry("Cardinal", "DISTRHO/Cardinal", "GPL-3.0", &["win64", "installer.exe"], "arm", "A whole wall of modules to wire up"),
    entry("Shortcircuit XT", "surge-synthesizer/shortcircuit-xt", "MIT", &["win64", ".zip"], "arm", "Plays recordings as instruments (still being made)"),
    entry("amsynth", "amsynth/amsynth", "GPL-2.0", &["windows.exe"], "arm", "A small, simple synthesizer"),
    entry("sfizz", "sfztools/sfizz-ui", "BSD-2-Clause", &["win64.exe"], "arm", "Plays sampled instruments in the SFZ format, such as those of the sound finder"),
    entry("Dragonfly Reverb", "michaelwillis/dragonfly-reverb", "GPL-3.0", &["win64.zip"], "arm", "Four echoes of halls, rooms and plates"),
    entry("Chow Tape Model", "jatinchowdhury18/AnalogTapeModel", "GPL-3.0", &["Win", ".exe"], "arm", "Makes a sound as if it came from an old tape"),
];

struct Free {
    note: String,
    got: Vec<usize>,
}

impl Free {
    fn draw(&self, busy: Option<usize>) {
        let line = |t: &str, quiet: bool| json!({ "kind": "text", "text": t, "quiet": quiet });
        let mut l = vec![line("Free instruments and effects by others. They are programs, so Kanade asks you before it starts one.", true)];
        if !self.note.is_empty() { l.push(line(&self.note, false)) }
        for (i, x) in LIST.iter().enumerate() {
            let label = if busy == Some(i) { "Fetching..." } else if self.got.contains(&i) { "Fetched" } else { "Get the newest" };
            l.push(json!({ "kind": "card", "items": [{ "kind": "text", "text": x.name }, line(&format!("{} ({})", x.about, x.licence), true), { "kind": "row", "items": [
                { "kind": "button", "id": format!("{i}"), "label": label, "off": busy.is_some() || self.got.contains(&i) }, { "kind": "link", "label": "Page", "url": format!("https://github.com/{}", x.at) }] }] }));
        }
        desk::show(Value::Array(l));
    }
}

fn get(x: &Entry) -> desk::Answer<String> {
    let v = desk::fetch_json(&format!("https://api.github.com/repos/{}/releases/latest", x.at), &[("Accept", "application/vnd.github+json")])?;
    let fits = |n: &str| x.file.0.iter().all(|w| n.contains(w)) && !n.to_lowercase().contains(x.file.1);
    let file = v["assets"].as_array().into_iter().flatten().find(|a| a["name"].as_str().is_some_and(fits)).ok_or(format!("The newest version of {} has no file for Windows that I know. Look at its page", x.name))?;
    let (name, url) = (file["name"].as_str().unwrap_or(""), file["browser_download_url"].as_str().unwrap_or(""));
    desk::add_program(url, name, &desk::Made { title: x.name, maker: x.at.split('/').next().unwrap_or(""), licence: x.licence, link: &format!("https://github.com/{}", x.at) })?;
    Ok(v["tag_name"].as_str().unwrap_or("").to_owned())
}

impl Panel for Free {
    const ABOUT: &str = r#"{
        "name": "free_instruments", "title": "Free instruments", "about": "Fetches free, open-source instruments and effects made by others", "author": "Kanade", "licence": "MIT OR Apache-2.0",
        "panel": true,
        "wants": { "programs": true, "sites": ["api.github.com", "github.com", "*.githubusercontent.com"] }
    }"#;

    fn new() -> Self {
        Self { note: String::new(), got: vec![] }
    }
    fn open(&mut self, _: &Event) {
        self.draw(None);
    }
    fn press(&mut self, id: &str, _: &Event) {
        let Some((i, x)) = id.parse().ok().and_then(|i: usize| Some((i, LIST.get(i)?))) else { return };
        self.note.clear();
        self.draw(Some(i));
        self.note = match get(x) {
            Ok(v) => { self.got.push(i); format!("{} {v} is here. Kanade asks you now whether to start it.", x.name) }
            Err(e) => e,
        };
        self.draw(None);
    }
}

panel!(Free);
