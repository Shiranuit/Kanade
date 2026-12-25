# Kanade

A music studio that people and AI assistants can use together. *Kanade* (奏で) is Japanese for "playing music".

**Status:** early development. The song model and the VST3 host work; the audio engine, window and MCP server are next.

| Crate | What it does |
|---|---|
| `kanade-core` | Songs, undo history, music theory, MIDI and `.kanade` files |
| `kanade-vst3` | Loads VST3 plugins, plays them, saves their settings and opens their windows |

## Try the plugin host (Windows)

```
cargo run --example probe -- "C:/Program Files/Common Files/VST3/YourPlugin.vst3" --window 10
```

## Licence

MIT or Apache-2.0, at your choice. VST is a registered trademark of Steinberg Media Technologies GmbH.
