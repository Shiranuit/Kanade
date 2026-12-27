//! One assistant connects another, in a made-up user's folder.

mod common;

use common::*;
use kanade_studio::serve;
use serde_json::json;

#[test]
fn an_assistant_connects_another() {
    let home = std::env::temp_dir().join(format!("kanade-assistants-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    unsafe { std::env::set_var("KANADE_ASSISTANTS", &home) };
    let (channel, dir, studio) = setup("connect");
    serve::start(studio, channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Tester");
    assert!(a.ok("settings", json!({})).contains("Claude Code not found on this computer; Codex not connected; Antigravity not found"));
    assert!(a.no("settings", json!({"connect": "antigravity"})).contains("not found"));
    assert!(!home.join(".gemini").exists());

    std::fs::create_dir_all(home.join(".gemini/antigravity")).unwrap();
    for (name, file) in [("codex", ".codex/config.toml"), ("antigravity", ".gemini/config/mcp_config.json")] {
        assert!(a.ok("settings", json!({"connect": name})).contains(" is connected. "));
        let t = std::fs::read_to_string(home.join(file)).unwrap();
        assert!(t.contains("kanade") && t.contains("mcp"), "{t}");
    }
    assert!(a.ok("settings", json!({})).contains("Codex connected; Antigravity connected"));
    std::fs::write(home.join(".codex/config.toml"), "[mcp_servers.kanade]\ncommand = 'X:/old/kanade.exe'\n").unwrap();
    assert!(a.ok("settings", json!({"disconnect": "antigravity"})).contains("Codex connected to another Kanade, X:/old/kanade.exe; Antigravity not connected"));

    // Claude Code writes its own settings, so without its program there is only the line to run.
    std::fs::write(home.join(".claude.json"), "{}").unwrap();
    assert!(a.no("settings", json!({"connect": "claude_code"})).contains("not found"));
    assert_eq!(std::fs::read_to_string(home.join(".claude.json")).unwrap(), "{}");
    drop(a);
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(home).unwrap();
}
