//! Connects assistants to Kanade: writes into their own settings how to start `kanade mcp`.
//!
//! Only the entry named "kanade" is touched. Everything else in those files stays as it is, letter by letter.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use kanade_core::{Error, Result, fail};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use toml_edit::{DocumentMut, Item, Table, TableLike, value};

const NAME: &str = "kanade";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Assistant {
    ClaudeCode,
    Codex,
    Antigravity,
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// The assistant is not on this computer.
    Missing,
    Free,
    /// It starts this Kanade.
    Connected,
    /// It starts a Kanade in another place.
    Other(PathBuf),
    /// Kanade is in its list, but was switched off there.
    Off,
}

impl State {
    pub fn text(&self) -> String {
        match self {
            Self::Missing => "not found on this computer".into(),
            Self::Free => "not connected".into(),
            Self::Connected => "connected".into(),
            Self::Other(p) => format!("connected to another Kanade, {}", p.display()),
            Self::Off => "connected, but switched off there".into(),
        }
    }
}

/// How an assistant starts Kanade.
struct Entry {
    command: PathBuf,
    on: bool,
}

/// Where assistants keep their settings. `KANADE_ASSISTANTS` names another folder to look in, for tests.
struct Homes {
    home: PathBuf,
    other: bool,
}

impl Homes {
    fn find() -> Result<Self> {
        if let Some(p) = std::env::var_os("KANADE_ASSISTANTS") { return Ok(Self { home: p.into(), other: true }) }
        match std::env::home_dir() { Some(home) => Ok(Self { home, other: false }), None => fail("The user's folder was not found") }
    }
    /// The folder a variable names, or one in the user's folder.
    fn folder(&self, variable: &str, usual: &str) -> PathBuf {
        std::env::var_os(variable).filter(|v| !self.other && !v.is_empty()).map_or_else(|| self.home.join(usual), PathBuf::from)
    }
    fn claude(&self) -> PathBuf {
        self.folder("CLAUDE_CONFIG_DIR", "").join(".claude.json")
    }
    fn codex(&self) -> PathBuf {
        self.folder("CODEX_HOME", ".codex").join("config.toml")
    }
    fn antigravity(&self) -> PathBuf {
        self.home.join(".gemini/config/mcp_config.json")
    }
    /// Claude Code changes its settings all the time, so Kanade asks it to add the entry and never writes there itself.
    fn claude_program(&self) -> Option<PathBuf> {
        let path = if self.other { None } else { std::env::var_os("PATH") };
        let folders = std::iter::once(self.home.join(".local/bin")).chain(path.iter().flat_map(std::env::split_paths));
        let names: &[&str] = if cfg!(windows) { &["claude.exe", "claude.cmd"] } else { &["claude"] };
        folders.flat_map(|f| names.iter().map(move |n| f.join(n))).find(|f| f.is_file())
    }
}

/// The Kanade that runs now.
fn program() -> Result<PathBuf> {
    Ok(std::env::current_exe()?)
}

fn same(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// The text of a settings file, empty when there is none yet.
fn text(file: &Path) -> Result<String> {
    match std::fs::read_to_string(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        t => t.map_err(|e| Error(format!("{} cannot be read: {e}", file.display()))),
    }
}

/// Replaces a settings file in one go, so that it is never half written.
fn put(file: &Path, text: &str) -> Result<()> {
    // Settings kept elsewhere through a link stay there.
    let file = file.canonicalize().unwrap_or_else(|_| file.to_owned());
    if let Some(d) = file.parent() { std::fs::create_dir_all(d)? }
    let new = file.with_extension("kanade-new");
    let done = std::fs::write(&new, text).and_then(|_| std::fs::rename(&new, &file));
    if done.is_err() { let _ = std::fs::remove_file(&new); }
    done.map_err(|e| Error(format!("{} cannot be changed: {e}", file.display())))
}

/// The parts of a JSON object in their order, each as it was written.
#[derive(Default)]
struct Parts(Vec<(String, Box<RawValue>)>);

impl<'de> Deserialize<'de> for Parts {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Look;
        impl<'de> serde::de::Visitor<'de> for Look {
            type Value = Parts;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("an object") }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut m: A) -> std::result::Result<Parts, A::Error> {
                let mut l = vec![];
                while let Some(x) = m.next_entry()? { l.push(x) }
                Ok(Parts(l))
            }
        }
        d.deserialize_map(Look)
    }
}

impl Parts {
    fn read(text: &str, file: &Path) -> Result<Self> {
        let text = text.trim_start_matches('\u{feff}');
        if text.trim().is_empty() { return Ok(Self::default()) }
        serde_json::from_str(text).map_err(|e| Error(format!("{} is not written as expected, so it was left alone: {e}", file.display())))
    }
    fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|x| x.0 == name).map(|x| x.1.get())
    }
    fn set(&mut self, name: &str, text: String) -> Result<()> {
        let v = RawValue::from_string(text).map_err(|e| Error(e.to_string()))?;
        match self.0.iter_mut().find(|x| x.0 == name) { Some(x) => x.1 = v, None => self.0.push((name.into(), v)) }
        Ok(())
    }
    fn remove(&mut self, name: &str) {
        self.0.retain(|x| x.0 != name)
    }
    fn write(&self, depth: usize) -> String {
        if self.0.is_empty() { return "{}".into() }
        let gap = "  ".repeat(depth);
        let lines: Vec<String> = self.0.iter().map(|(k, v)| format!("{gap}  {}: {}", serde_json::json!(k), v.get())).collect();
        format!("{{\n{}\n{gap}}}", lines.join(",\n"))
    }
}

/// The entry of Kanade among the servers of a JSON file.
fn json_entry(file: &Path) -> Result<Option<Entry>> {
    #[derive(Deserialize)]
    struct Server { command: Option<PathBuf>, #[serde(default)] disabled: bool }
    let all = Parts::read(&text(file)?, file)?;
    let Some(servers) = all.get("mcpServers") else { return Ok(None) };
    let servers = Parts::read(servers, file)?;
    Ok(servers.get(NAME).and_then(|s| serde_json::from_str::<Server>(s).ok()).map(|s| Entry { command: s.command.unwrap_or_default(), on: !s.disabled }))
}

/// Adds Kanade to the servers of a JSON file, or takes it out.
fn json_change(file: &Path, program: Option<&Path>) -> Result<()> {
    let old = text(file)?;
    let mut all = Parts::read(&old, file)?;
    let mut servers = Parts::read(all.get("mcpServers").unwrap_or_default(), file)?;
    match program {
        Some(p) => {
            // What the user has set for it besides, such as tools that are left out, stays.
            let mut own = servers.get(NAME).map(|s| Parts::read(s, file)).transpose()?.unwrap_or_default();
            own.set("command", serde_json::json!(p).to_string())?;
            // Antigravity gives up on a tool after 180 seconds.
            if own.get("args").is_none_or(|a| !a.contains("\"mcp\"") || a.split_whitespace().collect::<String>() == "[\"mcp\"]") { own.set("args", "[\"mcp\", \"--wait\", \"150\"]".into())? }
            own.remove("disabled");
            servers.set(NAME, own.write(2))?;
        }
        None => servers.remove(NAME),
    }
    all.set("mcpServers", servers.write(1))?;
    put(file, &(all.write(0) + "\n"))
}

fn toml(file: &Path) -> Result<(String, DocumentMut)> {
    let old = text(file)?;
    // The message alone: the lines around may hold secrets.
    let doc = old.parse::<DocumentMut>().map_err(|e| Error(format!("{} is not written as expected, so it was left alone: {}", file.display(), e.message())))?;
    Ok((old, doc))
}

fn codex_entry(file: &Path) -> Result<Option<Entry>> {
    let (_, doc) = toml(file)?;
    let own = doc.get("mcp_servers").and_then(|s| s.get(NAME));
    Ok(own.map(|s| Entry { command: s.get("command").and_then(Item::as_str).unwrap_or_default().into(), on: s.get("enabled").and_then(Item::as_bool) != Some(false) }))
}

fn codex_change(file: &Path, program: Option<&Path>) -> Result<()> {
    let (old, mut doc) = toml(file)?;
    let group = || { let mut t = Table::new(); t.set_implicit(true); Item::Table(t) };
    let odd = || Error(format!("{} is not written as expected, so it was left alone", file.display()));
    let servers: &mut dyn TableLike = doc.entry("mcp_servers").or_insert_with(group).as_table_like_mut().ok_or_else(odd)?;
    match program {
        Some(p) => {
            if servers.get(NAME).is_none() { servers.insert(NAME, Item::Table(Table::new())); }
            let own = servers.get_mut(NAME).and_then(Item::as_table_like_mut).ok_or_else(odd)?;
            own.insert("command", value(p.display().to_string()));
            let args: Vec<&str> = own.get("args").and_then(Item::as_array).map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
            // Codex gives up on a tool after a minute unless told otherwise, too soon for a user who listens to ideas.
            if !args.contains(&"mcp") || (args == ["mcp"] && own.get("tool_timeout_sec").is_none()) {
                own.insert("args", value(toml_edit::Array::from_iter(["mcp", "--wait", "300"])));
                own.insert("tool_timeout_sec", value(330));
            }
            own.remove("enabled");
        }
        None => { servers.remove(NAME); }
    }
    let new = doc.to_string();
    put(file, &if old.contains("\r\n") { new.replace("\r\n", "\n").replace('\n', "\r\n") } else { new })
}

/// Has Claude Code change its own list of servers.
fn claude_change(homes: &Homes, program: Option<&Path>) -> Result<()> {
    let Some(claude) = homes.claude_program() else { return fail("The command \"claude\" was not found. Run the line that Kanade shows for it yourself") };
    let run = |args: &[&std::ffi::OsStr]| -> Result<()> {
        let mut c = Command::new(&claude);
        c.args(args).stdin(Stdio::null()).current_dir(&homes.home);
        if homes.other { c.env("CLAUDE_CONFIG_DIR", &homes.home); }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000);
        }
        let out = c.output()?;
        if out.status.success() { return Ok(()) }
        let said = [out.stderr, out.stdout].concat();
        fail(format!("Claude Code answered: {}", String::from_utf8_lossy(&said).trim()))
    };
    // It refuses a name that is taken.
    if json_entry(&homes.claude())?.is_some() { run(&["mcp", "remove", "--scope", "user", NAME].map(AsRef::as_ref))? }
    match program {
        Some(p) => run(&["mcp".as_ref(), "add".as_ref(), "--scope".as_ref(), "user".as_ref(), NAME.as_ref(), "--".as_ref(), p.as_os_str(), "mcp".as_ref()]),
        None => Ok(()),
    }
}

impl Assistant {
    pub const ALL: [Self; 3] = [Self::ClaudeCode, Self::Codex, Self::Antigravity];

    pub fn name(self) -> &'static str {
        match self { Self::ClaudeCode => "Claude Code", Self::Codex => "Codex", Self::Antigravity => "Antigravity" }
    }

    /// The line that connects it by hand, in a terminal.
    pub fn line(self) -> String {
        let p = program().unwrap_or_default();
        let start = match self { Self::ClaudeCode => "claude mcp add --scope user", Self::Codex => "codex mcp add", Self::Antigravity => "agy mcp add" };
        format!("{start} {NAME} -- \"{}\" mcp", p.display())
    }

    /// What the user does so that it notices.
    pub fn then(self) -> &'static str {
        match self {
            Self::ClaudeCode => "New sessions have it. In one that is open already, type /mcp",
            Self::Codex => "Its app, command line and editor extension share this. Restart Codex so that it notices",
            Self::Antigravity => "Its app, editor and command line share this. Restart Antigravity so that it notices",
        }
    }

    pub fn state(self) -> Result<State> {
        let h = Homes::find()?;
        let (here, entry) = match self {
            Self::ClaudeCode => (h.claude().exists() || h.claude_program().is_some(), json_entry(&h.claude())?),
            Self::Codex => (h.codex().parent().is_some_and(Path::is_dir), codex_entry(&h.codex())?),
            Self::Antigravity => {
                let installed = std::env::var_os("LOCALAPPDATA").filter(|_| !h.other).is_some_and(|p| Path::new(&p).join("Programs/Antigravity").is_dir());
                (installed || [".gemini/config", ".gemini/antigravity", ".gemini/antigravity-cli", ".antigravity"].iter().any(|d| h.home.join(d).is_dir()), json_entry(&h.antigravity())?)
            }
        };
        Ok(match entry {
            None if here => State::Free,
            None => State::Missing,
            Some(e) if !e.on => State::Off,
            Some(e) if same(&e.command, &program()?) => State::Connected,
            Some(e) => State::Other(e.command),
        })
    }

    fn change(self, program: Option<&Path>) -> Result<()> {
        let h = Homes::find()?;
        match self {
            Self::ClaudeCode => claude_change(&h, program),
            Self::Codex => codex_change(&h.codex(), program),
            Self::Antigravity => json_change(&h.antigravity(), program),
        }
    }

    /// Makes it start this Kanade.
    pub fn connect(self) -> Result<()> {
        if self.state()? == State::Missing { return fail(format!("{} was {}", self.name(), State::Missing.text())) }
        self.change(Some(&program()?))
    }

    pub fn disconnect(self) -> Result<()> {
        if matches!(self.state()?, State::Missing | State::Free) { return Ok(()) }
        self.change(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kanade-connect-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn codex_keeps_everything_else() {
        let d = place("codex");
        let f = d.join("config.toml");
        let own = "# mine\r\nmodel = \"x\"   # good\r\n\r\n[mcp_servers.other]\r\ncommand = \"uvx\"\r\n\r\n[tui]\r\na = 1\r\n";
        std::fs::write(&f, own).unwrap();
        assert!(codex_entry(&f).unwrap().is_none());
        codex_change(&f, Some(Path::new(r"C:\My programs\kanade.exe"))).unwrap();
        let t = std::fs::read_to_string(&f).unwrap();
        assert!(own.lines().all(|l| t.contains(&format!("{l}\r\n"))) && !t.replace("\r\n", "").contains('\n'), "{t}");
        assert!(t.contains("[mcp_servers.kanade]\r\ncommand = 'C:\\My programs\\kanade.exe'\r\nargs = [\"mcp\", \"--wait\", \"300\"]\r\ntool_timeout_sec = 330\r\n"), "{t}");
        // What the user adds stays when the program has moved; being switched off does not.
        std::fs::write(&f, t.replace("[\"mcp\", \"--wait\", \"300\"]\r\ntool_timeout_sec = 330\r\n", "[\"mcp\", \"--no-window\"]\r\nenabled = false\r\ntool_timeout_sec = 90\r\n")).unwrap();
        assert!(!codex_entry(&f).unwrap().unwrap().on);
        codex_change(&f, Some(Path::new("D:/kanade.exe"))).unwrap();
        let (t, e) = (std::fs::read_to_string(&f).unwrap(), codex_entry(&f).unwrap().unwrap());
        assert!(e.on && e.command == Path::new("D:/kanade.exe") && t.contains("--no-window") && t.contains("tool_timeout_sec = 90"), "{t}");
        codex_change(&f, None).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), own);
        // Nothing is lost when it cannot be understood, and nothing of it is told.
        std::fs::write(&f, "token = \"secret\n").unwrap();
        let e = codex_change(&f, Some(Path::new("x"))).unwrap_err().0;
        assert!(e.contains("left alone") && !e.contains("secret"), "{e}");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "token = \"secret\n");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn json_keeps_everything_else() {
        let d = place("json");
        let f = d.join("config/mcp_config.json");
        // No file yet, and an empty one.
        for empty in [false, true] {
            if empty { std::fs::write(&f, "").unwrap() }
            json_change(&f, Some(Path::new(r"C:\a b\kanade.exe"))).unwrap();
            assert_eq!(std::fs::read_to_string(&f).unwrap(), "{\n  \"mcpServers\": {\n    \"kanade\": {\n      \"command\": \"C:\\\\a b\\\\kanade.exe\",\n      \"args\": [\"mcp\", \"--wait\", \"150\"]\n    }\n  }\n}\n");
        }
        let own = "{\n  \"z\": 1.50,\n  \"mcpServers\": {\n    \"other\": { \"command\": \"npx\",  \"args\": [] }\n  },\n  \"a\": null\n}\n";
        std::fs::write(&f, own).unwrap();
        json_change(&f, Some(Path::new("k"))).unwrap();
        let t = std::fs::read_to_string(&f).unwrap();
        std::fs::write(&f, t.replace("[\"mcp\", \"--wait\", \"150\"]", "[\"mcp\"], \"disabledTools\": [\"record\"], \"disabled\": true")).unwrap();
        assert!(!json_entry(&f).unwrap().unwrap().on);
        json_change(&f, Some(Path::new("k2"))).unwrap();
        let (t, e) = (std::fs::read_to_string(&f).unwrap(), json_entry(&f).unwrap().unwrap());
        assert!(e.on && e.command == Path::new("k2") && t.contains("[\"record\"]"), "{t}");
        json_change(&f, None).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), own);
        std::fs::write(&f, "{ // mine\n}").unwrap();
        assert!(json_change(&f, Some(Path::new("k"))).unwrap_err().0.contains("left alone"));
        std::fs::remove_dir_all(d).unwrap();
    }
}
