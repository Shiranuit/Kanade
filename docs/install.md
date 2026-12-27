# Install

Files for every system are attached to the [releases](https://github.com/Shiranuit/Kanade/releases). Kanade needs no installer: unpack it and start it.

| | Windows | Linux | macOS |
|---|---|---|---|
| File | `kanade-…-windows-x64.zip` | `kanade-…-linux-x64.tar.gz` | `kanade-…-macos-arm64.zip` |
| Plugins (VST3, VST2, FL Studio) | yes | not yet | not yet |
| WAV, FLAC, OGG | yes | yes | yes |
| MP3, M4A | yes | not yet | not yet |

**Windows.** Keep `kanade-plugin.exe` beside `kanade.exe`: plugins run in it. The files are not signed, so Windows may warn at the first start. Choose *More info*, then *Run anyway*.

**Linux.** For 64-bit Intel and AMD computers, with Ubuntu 24.04, Debian 13, Fedora 40 or anything newer. Needs ALSA (PipeWire and PulseAudio offer it too) and a graphics driver with Vulkan or OpenGL. Most desktops have all of it. If the window does not open on Ubuntu or Debian:

```
sudo apt install libasound2t64 libxkbcommon-x11-0 mesa-vulkan-drivers
```

For the menu, copy `kanade.desktop` to `~/.local/share/applications`, `kanade.png` to `~/.local/share/icons`, and `kanade` to a folder of your `PATH`.

**macOS.** For computers with Apple silicon, macOS 11 or later. The app is not signed by a registered developer, so macOS refuses it at first. Allow it with:

```
xattr -dr com.apple.quarantine Kanade.app
```

## Build it yourself

You need [Rust](https://rustup.rs) and a C++ compiler: the MSVC build tools on Windows, Xcode's command line tools on macOS, `g++` on Linux. Linux also needs some libraries:

```
sudo apt install libasound2-dev libwayland-dev libxkbcommon-dev
```

Then:

```
git clone https://github.com/Shiranuit/Kanade.git
cd Kanade
cargo build --release --workspace
```

The programs are in `target/release`.

## Where Kanade keeps its things

In `%LOCALAPPDATA%\Kanade` on Windows, and `~/.kanade` elsewhere: settings, your scripts, recordings, copies of unsaved songs, and `last-crash.txt` if something went wrong. Set `KANADE_HOME` to use another folder.
