# How Kanade is built

Kanade is written in Rust. The window uses [egui](https://github.com/emilk/egui), drawn with wgpu.

| Crate | What it does |
|---|---|
| `kanade-core` | Songs, undo, music theory, MIDI and `.kanade` files. No sound, no windows |
| `kanade-engine` | Instruments, effects and mixer. Playing live and writing files use the same path, so they match |
| `kanade-export` | Sound files, loudness and pictures of sound |
| `kanade-vst3`, `kanade-vst2` | Load plugins, play them, open their windows |
| `kanade-plugins` | Runs each plugin in its own process. Also finds and sorts plugins, and speaks to FL Studio |
| `kanade-studio` | Everything Kanade can do, for several songs at once. Holds the tools for assistants, and scripts |
| `kanade-app` | The window, and the program `kanade` |

Beside them lie `library`, the ready-made sounds as text, and `library/sources`, which says how free collections of recordings become instruments (`sources.rs` fetches and prepares them, `packs.rs` plays them, and `library/make_recipes.py` wrote the numbers). No recordings are in this repository. Then there is `extensions`, with a workspace of its own for WebAssembly.

## Rules worth keeping

- **One way in.** The window, assistants and scripts all change songs through `kanade-studio`. Whatever one can do, the others can.
- **The audio thread never waits.** It plays a finished plan, block by block. It takes no locks and no memory. Plans are worked out elsewhere and handed over.
- **Tracks are shared between cores.** Each track is a job that begins once all it hears are done, so the sound is the same, to the last bit, on one core and on many. Helpers sleep while there is little to do, and whatever nobody has begun, the audio thread does itself (`crew.rs`). Sound asks for the fast cores of a processor that has slow ones too.
- **Chords are played together.** The notes of a chord go through each node of an instrument side by side, up to eight at once. Each gives the same samples as by itself. `cargo run --release -p kanade-engine --example nodes` and `--example speed` tell what sounds and whole songs need.
- **Unchanged tracks rest.** Their finished sound is kept on disk and streamed from there (`reel.rs`), a few seconds ahead of what is heard. A file is named after everything that shapes the track, so a change is noticed by itself (`kept.rs`). When only notes have changed, the stretch around them is played again and joined to the rest: chance in an instrument belongs to each note, so the old and the new sound are the same again soon after. Both play for a moment while one takes over from the other, and a loop has a sound of its own that rings on into the next round (`turns.rs`).
- **Silence costs nothing.** An effect that gets silence and has nothing left inside rests until sound comes in. Plugins, and effects from nodes that move by themselves, go on.
- **A plugin can crash.** Sound goes to its process through shared memory, everything else as lines of JSON. If it dies, the song goes on.
- **Every change is a step.** `Song::edit` works on a copy, which takes the song's place only if all went well.
- **Sounds can change while they play.** A changed patch is built beside the old one, takes over its notes, and numbers glide to their new values.
- **Extensions are closed in.** Wasmtime runs them with a limit on time and memory. Nodes have no way out at all. Panels can ask for a few things through three functions (`desk.rs` in the engine), and `desks.rs` in the studio answers only what the user allowed. A panel describes itself once as data; the window draws that at every frame without asking the program.
- **Kanade is polite.** Heavy work uses a limited number of processor cores, at low priority.

## Working on it

```
cargo build --workspace     # builds the program that holds plugins too
cargo run -p kanade-app
cargo test --workspace
```

`cargo test -p kanade-studio --test library -- --nocapture` measures every ready-made sound: tuning, loudness, and whether it ends. Real instruments are only measured where `KANADE_INSTRUMENTS` names a folder that has them. `cargo run --release -p kanade-studio --example collect -- <folder> vsco-2-ce` makes one, in `<folder>/instruments`.

Set `KANADE_SILENT=1` for tests, so that nothing is heard and no microphone opened. With `KANADE_SILENT=clock` not even a sound card is needed: the clock drives the song, as on GitHub. The VST2 tests build a small plugin of their own.

To look at one plugin without Kanade:

```
cargo run -p kanade-vst3 --example probe -- "C:/Program Files/Common Files/VST3/Plugin.vst3" --window 10
cargo run -p kanade-vst2 --example probe -- "C:/Program Files/VstPlugins/Plugin.dll" --window 10
```

The VST2 part was written from publicly known facts about the interface, and contains nothing from Steinberg's kit.

To hear how a ready-made sound compares with a real one, `cargo run -p kanade-studio --example notes` writes single notes of it, at any key and strength, to be measured beside recordings.

Patches are not walked through as a graph while they play. Each is turned once into a short list of steps in the right order, which work on 32 samples at a time. Numbers are worked out beforehand, what is written twice is worked out once, and what nobody hears is left out. On processors with AVX2 the same steps run in a version made for it, which gives exactly the same sound. `cargo run --release -p kanade-engine --example nodes` tells how much time every sound needs and, given a folder, whether a change altered any. The nodes themselves are Rust; extensions are turned into machine code.

## The icon

`assets/kanade.svg` is the original: a K made of a string that swings, and the sound leaving it. The `.ico`, `.icns` and `.png` files beside it are drawn from it. After a change, draw them again.
