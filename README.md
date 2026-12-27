<div align="center">

<img src="assets/kanade.svg" width="112" alt="">

# Kanade

**A music studio that people and AI assistants use together.**

[Get started](docs/first-song.md) · [Documentation](docs/README.md) · [Releases](https://github.com/Shiranuit/Kanade/releases)

</div>

![Kanade's window](docs/window.png)

*Kanade* (奏で) is Japanese for "playing music". Write, mix and export songs in the window, or let an assistant do it beside you. Whatever one of you can do, the other can too, and every change can be undone.

> **Early development.** Made and tried on Windows first. Linux and macOS have [nearly everything](#what-works-where) but plugins.

## Why Kanade

- **No knowledge of music software needed.** One track is one instrument. A new song shows the way, and Kanade suggests chords, checks your notes and says in plain words what is wrong with a mix.
- **Made for assistants.** Over 50 [MCP tools](docs/assistants.md). Ask for three ideas, switch each change on and off in your song, and keep what you like. Leave a comment on a few bars, and your assistant reads it, does the work and answers.
- **It hears for those who cannot.** Kanade measures tuning, balance, loudness and tone, so assistants and beginners know how something sounds.
- **Ready for games and films.** Seamless loops, layers that fit to the sample, scenes, sections, and [descriptions for engines](docs/export.md).
- **Sounds with nothing to buy.** Synths, pads, drums and effects are included, and real recorded instruments, from violin to harp, are a [free download](docs/sounds.md#real-instruments) that Kanade offers you. Open any of them in the [sound editor](docs/sound-editor.md), and change it with nodes and wires while it plays.
- **Your sounds too.** SoundFonts, folders of recordings, and [VST3, VST2 and FL Studio instruments](docs/sounds.md).
- **Open to more.** [Luau scripts](docs/scripts.md) use every tool as one step to undo. [Extensions in WebAssembly](docs/extensions.md) bring panels, settings and new sound maths, and can only do what you allow; two that come along find free sounds and instruments. [Trained networks](docs/models.md) can be added as tools, such as one that turns humming into notes.

## Install

Take the file for your system from the [releases](https://github.com/Shiranuit/Kanade/releases) and unpack it. More in [Install](docs/install.md).

### What works where

| | Windows | Linux | macOS |
|---|:---:|:---:|:---:|
| Write, play, mix and record songs | ✓ | ✓ | ✓ |
| Included sounds, real instruments, SoundFonts, sound editor | ✓ | ✓ | ✓ |
| Assistants (MCP), Luau scripts, extensions | ✓ | ✓ | ✓ |
| Export to WAV, FLAC and OGG | ✓ | ✓ | ✓ |
| Export to MP3 and M4A | ✓ | not yet | not yet |
| Keys of extensions stay when Kanade closes | ✓ | not yet | not yet |
| VST3 and VST2 plugins | ✓ | planned | later |
| FL Studio instruments | ✓ | – | – |

Plugins come to Linux next, and to macOS after that. Until then, a song that uses them opens there too, but their instruments are silent and their effects do nothing. Both systems are tested automatically, not yet by hand: [tell what goes wrong](https://github.com/Shiranuit/Kanade/issues).

### Build it yourself

You need [Rust](https://rustup.rs) and a C++ compiler:

```
cargo build --release --workspace
```

## Connect an assistant

Open *Settings > Assistants* and press **Connect** beside Claude Code, Codex or Antigravity.

Any other program that speaks MCP needs the command `kanade mcp`. It talks to Kanade through a private channel on your computer, never over the network. [More about assistants](docs/assistants.md)

## Licence

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your choice.

VST is a registered trademark of Steinberg Media Technologies GmbH. FL Studio is a trademark of Image-Line. Kanade contains nothing of either.
