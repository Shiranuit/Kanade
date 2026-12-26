//! Finds sounds that may be used in games and films: whole sampled instruments, and single sounds from Freesound and
//! Wikimedia Commons.

use kanade_extension::*;

struct Finder {
    found: Vec<Sound>,
    /// Where the next page of results begins.
    next: Option<String>,
    /// What the user is told at the bottom.
    note: String,
    got: Vec<String>,
}

#[derive(Clone)]
struct Sound {
    id: String,
    title: String,
    maker: String,
    licence: String,
    page: String,
    hear: String,
    /// Address and file name of what is added.
    get: (String, String),
    seconds: f64,
}

const PACKS: &str = "Whole instruments";
const FREESOUND: &str = "Freesound";
const COMMONS: &str = "Wikimedia Commons";
const FREE: &str = "Free for everything (CC0)";
const NAMED: &str = "Also if the maker must be named (CC BY)";

/// Recordings of real instruments, all CC0. Title, maker, repository, branch, size, what it is.
const PACK: [(&str, &str, &str, &str, &str, &str); 4] = [
    ("Versilian orchestra (VSCO 2 CE)", "Versilian Studios", "sgossner/VSCO-2-CE", "master", "2.3 GB", "Strings, winds, brass, harp, organ and percussion of an orchestra"),
    ("Versilian sample library (VCSL)", "Versilian Studios and others", "sgossner/VCSL", "master", "4 GB", "Hundreds of instruments: keys, bells, drums, plucked strings, winds, and rare ones"),
    ("Virtuosity Drums", "Versilian Studios and Karoryfer", "sfzinstruments/virtuosity_drums", "master", "1.2 GB", "A jazz drum kit, played with sticks and brushes from several distances"),
    ("Black and Green Guitars", "Karoryfer", "sfzinstruments/karoryfer.black-and-green-guitars", "main", "0.5 GB", "Electric guitars, plucked and muted"),
];

impl Finder {
    fn draw(&self, e: &Event, busy: Option<&str>) {
        let from = if e.text("from").is_empty() { PACKS } else { e.text("from") };
        let mut l = vec![json!({ "kind": "choice", "id": "from", "label": "Look in", "value": PACKS, "options": [PACKS, FREESOUND, COMMONS] })];
        let line = |t: &str, quiet: bool| json!({ "kind": "text", "text": t, "quiet": quiet });
        if from != PACKS {
            l.push(json!({ "kind": "field", "id": "words", "label": "Search", "hint": "wind, sword, taiko..." }));
            l.push(json!({ "kind": "choice", "id": "licence", "label": "Licence", "value": FREE, "options": [FREE, NAMED] }));
        }
        l.push(json!({ "kind": "button", "id": "search", "label": if from == PACKS { "Show" } else { "Search" }, "main": true, "off": busy.is_some() }));
        if from == FREESOUND && e.setting("key").is_empty() {
            l.push(line("Freesound wants a key of your own. It is free: ask for one on its page, and enter it under Settings > Extensions > Sound finder.", false));
            l.push(json!({ "kind": "link", "label": "Get a key", "url": "https://freesound.org/apiv2/apply" }));
        }
        if let Some(b) = busy { l.push(line(b, true)) }
        if !self.note.is_empty() { l.push(line(&self.note, false)) }
        for s in &self.found {
            let long = if s.seconds > 0.0 { format!(", {:.1} s", s.seconds) } else { String::new() };
            let mut b = vec![];
            if !s.hear.is_empty() { b.push(json!({ "kind": "button", "id": format!("hear {}", s.id), "label": "Listen" })) }
            let have = self.got.contains(&s.id);
            b.push(json!({ "kind": "button", "id": format!("get {}", s.id), "label": if have { "Added" } else { "Download" }, "off": have || busy.is_some() }));
            b.push(json!({ "kind": "link", "label": "Page", "url": s.page }));
            l.push(json!({ "kind": "card", "items": [{ "kind": "text", "text": s.title }, line(&format!("{} by {}{long}", s.licence, s.maker), true), { "kind": "row", "items": b }] }));
        }
        if self.next.is_some() { l.push(json!({ "kind": "button", "id": "more", "label": "More", "off": busy.is_some() })) }
        desk::show(Value::Array(l));
    }

    fn search(&mut self, e: &Event, more: bool) -> desk::Answer {
        let from = if more { self.next.take() } else { self.found.clear(); self.next = None; None };
        self.note.clear();
        match e.text("from") {
            FREESOUND => self.freesound(e, from),
            COMMONS => self.commons(e, from),
            _ => {
                self.found = PACK.iter().map(|(title, maker, at, branch, size, what)| Sound {
                    id: at.to_string(), title: format!("{title}: {what} ({size})"), maker: maker.to_string(), licence: "CC0".into(), page: format!("https://github.com/{at}"), hear: String::new(),
                    get: (format!("https://codeload.github.com/{at}/zip/refs/heads/{branch}"), format!("{title}.zip")), seconds: 0.0,
                }).collect();
                Ok(())
            }
        }
    }

    fn freesound(&mut self, e: &Event, from: Option<String>) -> desk::Answer {
        let key = e.setting("key");
        if key.is_empty() { return Ok(()) }
        let page: u32 = from.and_then(|p| p.parse().ok()).unwrap_or(1);
        let licence = if e.text("licence") == NAMED { "license:(\"Creative Commons 0\" OR \"Attribution\")" } else { "license:\"Creative Commons 0\"" };
        let v = desk::fetch_json(&format!("https://freesound.org/apiv2/search/?query={}&filter={}&fields=id,name,username,license,url,duration,previews&page_size=20&page={page}", desk::escaped(e.text("words")), desk::escaped(licence)), &[("Authorization", &format!("Token {key}"))])?;
        for r in v["results"].as_array().into_iter().flatten() {
            let t = |k: &str| r[k].as_str().unwrap_or("").to_owned();
            let l = t("license");
            // Asked for, but better checked: others may not be used in anything that earns money.
            let licence = if l.contains("publicdomain/zero") || l == "Creative Commons 0" { "CC0" } else if l.contains("licenses/by/") || l == "Attribution" { "CC BY" } else { continue };
            let hear = r["previews"]["preview-hq-ogg"].as_str().unwrap_or("").to_owned();
            let id = r["id"].to_string();
            self.found.push(Sound { get: (hear.clone(), format!("{}.ogg", t("name").trim_end_matches(".wav").trim_end_matches(".WAV"))), id, title: t("name"), maker: t("username"), licence: licence.into(), page: t("url"), hear, seconds: r["duration"].as_f64().unwrap_or(0.0) });
        }
        self.next = v["next"].is_string().then(|| (page + 1).to_string());
        self.note = if self.found.is_empty() { "Nothing was found.".into() } else { "Download adds the good preview (OGG). The original file is on its page, for those with an account.".into() };
        Ok(())
    }

    fn commons(&mut self, e: &Event, from: Option<String>) -> desk::Answer {
        let more = from.map_or(String::new(), |f| format!("&gsroffset={}&continue=gsroffset%7C%7C", desk::escaped(&f)));
        let v = desk::fetch_json(&format!("https://commons.wikimedia.org/w/api.php?action=query&format=json&formatversion=2&generator=search&gsrnamespace=6&gsrlimit=30&prop=imageinfo&iiprop=url%7Csize%7Cextmetadata&iiextmetadatafilter=LicenseShortName%7CArtist&gsrsearch={}{more}", desk::escaped(&format!("{} -\"Lingua Libre\" -pronunciation -pronounced -speaking -intitle:LL filetype:audio incategory:CC-Zero|CC-PD-Mark|PD-self|PD-user{}", e.text("words"), if e.text("licence") == NAMED { "|CC-BY-4.0|CC-BY-3.0|CC-BY-2.5|CC-BY-2.0" } else { "" }))), &[])?;
        if let Some(code) = v["error"]["code"].as_str() {
            return Err(if code.contains("busy") { "Wikimedia's search is too busy just now. Try again in a moment.".into() } else { format!("Wikimedia says: {}", v["error"]["info"].as_str().unwrap_or(code)) });
        }
        // Most of what lies there are spoken words, which nobody looks for here. The best come first by their `index`.
        let mut pages: Vec<&Value> = v["query"]["pages"].as_array().into_iter().flatten().collect();
        pages.sort_by_key(|p| p["index"].as_u64());
        for p in pages {
            let i = &p["imageinfo"][0];
            let m = |k: &str| plain(i["extmetadata"][k]["value"].as_str().unwrap_or(""));
            let licence = m("LicenseShortName");
            let l = licence.to_lowercase();
            let free = l.starts_with("cc0") || l.contains("public domain");
            // CC BY, but not CC BY-SA, which wants the whole piece to be shared alike.
            let named = l.starts_with("cc by") && !l.contains("-sa") && !l.contains("-nc") && !l.contains("-nd");
            if !free && !(named && e.text("licence") == NAMED) { continue }
            let title = p["title"].as_str().unwrap_or("").trim_start_matches("File:").to_owned();
            let url = i["url"].as_str().unwrap_or("").split('?').next().unwrap_or("").to_owned();
            let end = title.rsplit('.').next().unwrap_or("").to_lowercase();
            if !["ogg", "oga", "wav", "flac", "mp3"].contains(&end.as_str()) { continue }
            let name = if end == "oga" { title.replace(".oga", ".ogg") } else { title.clone() };
            self.found.push(Sound { id: p["pageid"].to_string(), title, maker: Some(m("Artist")).filter(|a| !a.is_empty()).unwrap_or("unknown".into()), licence, page: i["descriptionurl"].as_str().unwrap_or("https://commons.wikimedia.org").to_owned(), hear: url.clone(), get: (url, name), seconds: i["duration"].as_f64().unwrap_or(0.0) });
        }
        self.next = v["continue"]["gsroffset"].as_u64().map(|n| n.to_string());
        self.note = if self.found.is_empty() { if self.next.is_some() { "Nothing here with that licence. More may bring some." } else { "Nothing was found with that licence." }.into() } else { String::new() };
        Ok(())
    }
}

/// Text without the marks of a web page.
fn plain(html: &str) -> String {
    let (mut out, mut tag) = (String::new(), false);
    for c in html.chars() { match c { '<' => tag = true, '>' => tag = false, c if !tag => out.push(c), _ => {} } }
    out.replace("&amp;", "&").replace("&quot;", "\"").replace("&#039;", "'").split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Panel for Finder {
    const ABOUT: &str = r#"{
        "name": "sound_finder", "title": "Sound finder", "about": "Finds free sounds and whole sampled instruments, and adds them to your browser with their makers and licences", "author": "Kanade", "licence": "MIT OR Apache-2.0",
        "panel": true,
        "wants": { "sounds": true, "sites": ["freesound.org", "cdn.freesound.org", "commons.wikimedia.org", "upload.wikimedia.org", "codeload.github.com"] }
    }"#;

    fn new() -> Self {
        Self { found: vec![], next: None, note: String::new(), got: vec![] }
    }

    fn open(&mut self, e: &Event) {
        let _ = desk::show_settings(json!([
            { "kind": "text", "text": "Freesound wants a key of your own. It is free. Its keys are for uses that earn no money; ask Freesound first otherwise. The sounds have licences of their own.", "quiet": true },
            { "kind": "field", "id": "key", "label": "Freesound key", "secret": true },
            { "kind": "link", "label": "Get a key", "url": "https://freesound.org/apiv2/apply" }
        ]));
        self.draw(e, None);
    }

    fn press(&mut self, id: &str, e: &Event) {
        let done = match id.split_once(' ') {
            None if id == "from" => { self.found.clear(); self.next = None; self.note.clear(); Ok(()) }
            None if id == "licence" => Ok(()),
            None => {
                self.draw(e, Some("Searching..."));
                self.search(e, id == "more")
            }
            Some((what, id)) => match self.found.iter().find(|s| s.id == id).cloned() {
                None => Ok(()),
                Some(s) if what == "hear" => { self.note.clear(); desk::play(&s.hear) }
                Some(s) => {
                    self.note.clear();
                    self.draw(e, Some(&format!("Downloading {}...", s.title)));
                    let title = s.get.1.trim_end_matches(".zip");
                    desk::add_sound(&s.get.0, &s.get.1, &desk::Made { title, maker: &s.maker, licence: &s.licence, link: &s.page }).map(|at| {
                        self.note = format!("Added. You find it in the browser under Sounds, and here: {at}");
                        self.got.push(s.id);
                    })
                }
            },
        };
        if let Err(e) = done { self.note = e }
        self.draw(e, None);
    }
}

panel!(Finder);
