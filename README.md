# Kanade

A music studio that people and AI assistants can use together. *Kanade* (奏で) is Japanese for "playing music".

![Kanade's window](docs/window.png)

**Status:** early development, Windows first. You can write, mix, master and export songs in the window or through an assistant. Expect rough edges.

## What it does

- **Several songs at once.** Each has its own tab, sound and history. Different agents can work on different songs, or on the same one as you.
- **Patterns and a playlist.** Write notes in the piano roll, place patterns and recordings on tracks, mute, solo and rearrange.
- **Sounds.** A built-in synth, SoundFonts, folders of recordings, drum kits and VST3 plugins. Each plugin runs in a process of its own, so a crash never takes your song with it.
- **Harmony.** Chord names above the notes, scale shading, key guessing, clash checks. Japanese scales are included.
- **Mixing and mastering.** EQ, compressor, limiter, reverb, delay, saturator, chorus, stereo width, sends, automation, loudness targets.
- **Export.** WAV, FLAC, OGG, MP3 and M4A, seamless loops for games, one file per mixer track, MIDI.

## Build

You need Rust (nightly), CMake and the MSVC build tools.

```
cargo build --release --workspace
target/release/kanade.exe
```

Keep `kanade-plugin.exe` beside `kanade.exe`: plugins run in it.

## Connect an assistant

Kanade speaks MCP. For Claude Code:

```
claude mcp add --scope user kanade -- "C:/path/to/kanade.exe" mcp
```

`kanade mcp` joins the assistant to the running Kanade. When none is running, the first tool the assistant uses opens it; starting or resuming a session does not. With `kanade mcp --no-window` it starts without a window. Agents connect through a private channel on your computer, never over the network. Every tool names the song it is for, and every change can be undone.

## Parts

| Crate | What it does |
|---|---|
| `kanade-core` | Songs, undo history, music theory, MIDI and `.kanade` files |
| `kanade-engine` | Instruments, effects and mixer, played live or written to memory |
| `kanade-vst3` | Loads VST3 plugins, plays them, saves their settings and opens their windows |
| `kanade-plugins` | Runs each plugin in its own process and joins it to the engine |
| `kanade-export` | Sound files, loudness, spectrum pictures |
| `kanade-studio` | Everything above for several songs at once, and the MCP server |
| `kanade-app` | The window |

To try a single plugin: `cargo run --example probe -- "C:/Program Files/Common Files/VST3/YourPlugin.vst3" --window 10`

## Licence

MIT or Apache-2.0, at your choice. VST is a registered trademark of Steinberg Media Technologies GmbH.
