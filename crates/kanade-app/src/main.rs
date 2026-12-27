//! Kanade. Without arguments it opens the window.
//!
//! `kanade mcp` joins an agent to the running Kanade, starting it when needed.
//! `kanade mcp --no-window` does the same but starts it without a window.
//! `kanade serve` runs without a window until no agent has needed it for a while.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod beside;
mod ear;
mod weigh;
mod browser;
mod collection;
mod comments;
mod dialogs;
mod dock;
mod files;
mod embed;
mod helper;
mod layers;
mod look;
mod mixer;
mod origins;
mod panels;
mod roll;
mod nodes;
mod scripts;
mod sections;
mod sound;
mod timeline;
#[cfg(test)]
mod trial;
mod ideas;
mod versions;

use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use kanade_core::Result;
use kanade_studio::{Studio, home, serve};

/// Whether a window opens, and how long the assistant's program lets a tool wait. `None` for words it does not know.
fn bridge(words: &[&str]) -> Option<(bool, Option<u32>)> {
    match words {
        [] => Some((true, None)),
        ["--no-window", rest @ ..] => Some((false, bridge(rest)?.1)),
        ["--wait", n, rest @ ..] => Some((bridge(rest)?.0, Some(n.parse().ok()?))),
        _ => None,
    }
}

fn main() -> ExitCode {
    // Without a console, what went wrong would be lost.
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = std::fs::create_dir_all(home());
        let _ = std::fs::write(home().join("last-crash.txt"), format!("Kanade {}\n{info}\n{}", env!("CARGO_PKG_VERSION"), std::backtrace::Backtrace::force_capture()));
        usual(info);
    }));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match words[..] {
        ["mcp", ref more @ ..] if let Some((window, patience)) = bridge(more) => serve::bridge(&serve::channel(), patience, || launch(if window { &[] } else { &["serve"] })),
        ["serve"] => alone(),
        _ if words.iter().all(|w| w.to_lowercase().ends_with(".kanade")) => app::run(args.iter().map(PathBuf::from).collect()),
        _ => kanade_core::fail("Usage: kanade [mcp [--no-window] [--wait seconds] | serve | song.kanade ...]"),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn launch(args: &[&str]) -> std::io::Result<()> {
    let mut c = Command::new(std::env::current_exe()?);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window, and not ended together with the agent.
        c.creation_flags(0x0800_0000 | 0x0000_0200);
    }
    c.spawn().map(drop)
}

fn alone() -> Result<()> {
    let studio = Studio::new(&home());
    let agents = serve::start(studio.clone(), serve::channel())?;
    loop {
        std::thread::sleep(Duration::from_secs(1));
        if agents.alone() > Duration::from_secs(600) {
            studio.keep_copies();
            return Ok(());
        }
    }
}
