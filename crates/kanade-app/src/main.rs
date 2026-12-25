//! Kanade. Without arguments it opens the window.
//!
//! `kanade mcp` joins an agent to the running Kanade, starting it when needed.
//! `kanade mcp --no-window` does the same but starts it without a window.
//! `kanade serve` runs without a window until no agent has needed it for a while.

use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use kanade_core::Result;
use kanade_studio::{Studio, home, serve};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args[..] {
        ["mcp"] => serve::bridge(&serve::channel(), || launch(&[])),
        ["mcp", "--no-window"] => serve::bridge(&serve::channel(), || launch(&["serve"])),
        ["serve"] | [] => alone(),
        _ => kanade_core::fail("Usage: kanade [mcp [--no-window] | serve | song.kanade ...]"),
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
