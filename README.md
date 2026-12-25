# Kanade

A music studio that people and AI assistants can use together. *Kanade* (奏で) is Japanese for "playing music".

![Kanade's window](docs/window.png)

**Status:** early development, Windows first. You can write, mix, master and export songs in the window or through an assistant. Expect rough edges.

## What it does

- **Several songs at once.** Each has its own tab, sound and history. Different agents can work on different songs, or on the same one as you.
- **One track, one instrument.** Add a track, choose its sound, write its notes in the piano roll, press Space. A new song shows the way.
- **Samples.** Put several on one track. Cut, trim, turn round, retune and rearrange them, and give a single piece effects of its own.
- **Comments.** Choose part of a track, or some notes, and say what should change. Your assistant reads it, answers in the thread and does the work.
- **Sounds.** A built-in synth, SoundFonts, folders of recordings, drum kits and VST3 plugins. Plugins are sorted by kind and show their interface inside Kanade. Each runs in a process of its own, so a crash does not take your song with it. Any single sound can become an instrument: its note is recognized.
- **Recording.** From a microphone or from what the computer plays, alone or in time with the song.
- **Help with composing.** Chord rows by mood, what could come next, chords for a melody, and a look over your notes.
- **Your arrangement.** Drag the parts of the window where you like, or give them windows of their own.
- **Harmony.** Chord names above the notes, scale shading, key guessing, clash checks. Japanese scales are included.
- **Mixing and mastering.** EQ, compressor, limiter, reverb, delay, saturator, chorus, stereo width, sends, automation, loudness targets.
- **Export.** WAV, FLAC, OGG, MP3 and M4A, seamless loops for games, one file per track, MIDI. You decide how many processor cores this may use.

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

`kanade mcp` joins the assistant to the running Kanade. When none is running, the first tool the assistant uses opens it; starting or resuming a session does not. With `kanade mcp --no-window` it starts without a window. Agents connect through a private channel on your computer, never over the network. Every tool that works on a song names it, and every change to a song can be undone. What you can do in the window, an assistant can do too; while anything is being recorded, the window shows it.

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
