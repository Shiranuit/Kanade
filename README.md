<div align="center">

<img src="assets/kanade.svg" width="112" alt="">

# Kanade

**A music studio that people and AI assistants use together.**

[Get started](docs/first-song.md) · [Documentation](docs/README.md) · [Releases](https://github.com/Shiranuit/Kanade/releases)

</div>

![Kanade's window](docs/window.png)

*Kanade* (奏で) is Japanese for "playing music". Write, mix and export songs in the window, or let an assistant do it beside you. Whatever one of you can do, the other can too, and every change can be undone.

> **Early development.** Windows comes first. On Linux and macOS, plugins and MP3 export are still missing.

## Why Kanade

- **No knowledge of music software needed.** One track is one instrument. A new song shows the way, and Kanade suggests chords, checks your notes and says in plain words what is wrong with a mix.
- **Made for assistants.** Over 50 [MCP tools](docs/assistants.md). Leave a comment on a few bars, and your assistant reads it, does the work and answers.
- **It hears for those who cannot.** Kanade measures tuning, balance, loudness and tone, so assistants and beginners know how something sounds.
- **Ready for games and films.** Seamless loops, layers that fit to the sample, scenes, sections, and [descriptions for engines](docs/export.md).
- **Your sounds.** A built-in synth, SoundFonts, folders of recordings, [your own sounds from small parts](docs/scripts.md#sounds-of-your-own), and [VST3, VST2 and FL Studio instruments](docs/sounds.md).
- **Scripts.** [Luau](docs/scripts.md) programs that use every tool, as one step to undo.

## Install

Take the file for your system from the [releases](https://github.com/Shiranuit/Kanade/releases) and unpack it. More in [Install](docs/install.md).

To build it yourself, you need [Rust](https://rustup.rs) and a C++ compiler:

```
cargo build --release --workspace
```

## Connect an assistant

For Claude Code, once:

```
claude mcp add --scope user kanade -- "C:/path/to/kanade.exe" mcp
```

Any other program that speaks MCP needs the command `kanade mcp`. It talks to Kanade through a private channel on your computer, never over the network. [More about assistants](docs/assistants.md)

## Licence

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your choice.

VST is a registered trademark of Steinberg Media Technologies GmbH. FL Studio is a trademark of Image-Line. Kanade contains nothing of either.
