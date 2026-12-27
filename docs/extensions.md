# Extensions

An extension is a small [WebAssembly](https://webassembly.org) program that adds to Kanade. It can bring a node for the [sound editor](sound-editor.md), a panel in the window, a page in the settings, or all of these. Three come with Kanade:

| | |
|---|---|
| Sound finder | finds free sounds and whole sampled instruments, lets you hear them, and adds them to the browser with their makers and licences |
| Free instruments | fetches the newest versions of free, open-source instruments and effects |
| `fold` | a node that folds waves, for metallic overtones |

**Install** more under *Settings > Extensions*, or let an assistant do it. Panels are in the *View* menu. Songs carry the nodes they use, so they sound the same on another computer.

## What they may do

By itself an extension can do nothing outside of itself: no files, no network, no other programs. If it wants more it has to say so, and you decide when you first open its panel. You can change your mind at any time under *Settings > Extensions*.

| It asks to | and then it can |
|---|---|
| reach a site | send and get data there, over https. Each site is asked for by name, and forwarding to another one is refused |
| keep files | read and write in one folder of its own, 256 MB at most |
| add sounds | put sounds into Kanade's browser, always with a maker and a licence |
| fetch programs | download installers and archives with plugins. **Only you can start one**, in a question that Kanade asks. Neither extensions nor assistants can |
| work on songs | use the tools that assistants have, on the open song. Every change can be undone |

What you allow counts for this very program. If it is replaced by another one, even with the same name, you are asked again, and it does not get your keys.

**Keys and passwords** that an extension needs are kept by the system, not in a file: in the Credential Manager of Windows, the Keychain of macOS, or the place for passwords of a Linux desktop, such as GNOME Keyring or KWallet. A Linux without one forgets them when Kanade closes. Only that extension gets them: assistants see that there is one, not what it is.

One that calculates for too long, or fails, is stopped. The song and the window go on.

## Write a node in Rust

The folder [`extensions`](../extensions) has a kit and examples to copy. This is all of one that makes a sound louder:

```rust
use kanade_extension::*;

struct Louder;

impl Extension for Louder {
    const ABOUT: &str = r#"{
        "name": "louder", "about": "Makes a sound louder",
        "inputs": [
            { "name": "input", "low": -1, "high": 1 },
            { "name": "by", "value": 2, "low": 0, "high": 10 }
        ]
    }"#;
    fn new(_rate: f32) -> Self { Self }
    fn run(&mut self, input: [&[f32]; 8], left: &mut [f32], _right: &mut [f32]) {
        for (i, y) in left.iter_mut().enumerate() { *y = input[0][i] * input[1][i] }
    }
}

extension!(Louder);
```

```
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
```

Each note has its own `Louder`, so it can remember things between calls. A node can have up to 8 inputs. Those called `input`, `hz`, `velocity` and `gate` are connected by themselves when the node is added.

## Write a panel in Rust

A panel is a list of parts in JSON. Your program describes it once, and Kanade draws it, in its own style. Your program only runs again when something happens, so a slow answer from a site never stops the window. This one is in [`extensions/dice`](../extensions/dice/src/lib.rs):

```rust
use kanade_extension::*;

struct Dice { last: u32 }

impl Panel for Dice {
    const ABOUT: &str = r#"{ "name": "dice", "title": "Dice", "about": "A tempo by chance", "panel": true, "wants": { "songs": true } }"#;
    fn new() -> Self { Self { last: 7 } }

    fn open(&mut self, e: &Event) {
        let _ = desk::show_settings(json!([
            { "kind": "slider", "id": "slowest", "label": "Slowest tempo", "value": 60, "low": 40, "high": 120 }
        ]));
        let song = e.song.as_ref().map_or("no song", |s| &s.1);
        desk::show(json!([
            { "kind": "text", "text": format!("For {song}") },
            { "kind": "button", "id": "roll", "label": "Roll", "main": true }
        ]));
    }

    fn press(&mut self, _id: &str, e: &Event) {
        let slowest = e.settings["slowest"].as_f64().unwrap_or(60.0);
        self.last = self.last * 75 % 65537;
        let r = desk::tool("song_change", json!({ "bpm": slowest + (self.last % 60) as f64 }));
        desk::show(json!([
            { "kind": "text", "text": r.unwrap_or_else(|e| e) },
            { "kind": "button", "id": "roll", "label": "Again", "main": true }
        ]));
    }
}

panel!(Dice);
```

One program can be a node and a panel: `extension!(MyNode, MyPanel)`. One with settings but without a panel says `"settings": true` instead of `"panel": true`.

**The parts.** All that hold something have an `id`, under which `Event` gives what is in them.

| `kind` | |
|---|---|
| `heading`, `text` | `text`; a text can be `quiet` |
| `field` | something to type: `label`, `value`, `hint`. Enter in it is told as `press`. In the settings it can be `secret`, for keys |
| `choice` | one of the `options`. Choosing is told as `press` |
| `check` | a tick: `label`, `value`. Told as `press` |
| `slider` | a number from `low` to `high` |
| `button` | `label`, and if you like `main`, `hint` and `off` |
| `link` | opens `url` in the browser |
| `progress` | `value` from 0 to 1 |
| `row`, `card` | hold other `items`, beside each other or in a frame |
| `line` | a line between parts |

**The settings** have the same parts, on a page of their own under *Settings > Extensions*. Kanade draws and keeps them, tells your program with `set` when one changes, and gives all of them with every event.

**What it wants** stands in `wants`: `sites` (such as `["freesound.org", "*.wikimedia.org"]`), `files`, `sounds`, `programs` and `songs`. What it can ask for is in the module [`desk`](../extensions/kit/src/desk.rs): `fetch`, `post`, `read`, `write`, `list`, `delete`, `play`, `add_sound`, `add_program`, and `tool`, which uses any tool that works on songs. Each gives an error in plain words when it is not allowed; show it. [`extensions/trial`](../extensions/trial/src/lib.rs) uses every one of them, and [`extensions/sound_finder`](../extensions/sound_finder/src/lib.rs) is a real one.

An assistant sees a panel as text and can fill it in and press its buttons, with the tool `extensions`. You need to do nothing for that.

## Write one in anything else

Any language that builds WebAssembly without system functions will do. A node exports:

| | |
|---|---|
| `memory` | its memory, at most 64 MB |
| `about() -> i32` | where its description lies: JSON as above, ending with a zero |
| `inputs() -> i32` | where Kanade writes the inputs: 8 rows of 32 numbers (`f32`) |
| `outputs() -> i32` | where it writes what comes out: one row, or two if it says `"stereo": true` |
| `run(voice: i32, samples: i32)` | works out the next samples, 32 at most |
| `setup(rate: f32, voices: i32)` | if it likes: called once |
| `start(voice: i32)` | if it likes: a new note begins |

A panel exports `memory`, `about`, and:

| | |
|---|---|
| `room(bytes: i32) -> i32` | makes room for what Kanade wants to say, and tells where |
| `event(bytes: i32)` | reads it there, as JSON: `{"event": "open", "press" or "set", "id", "fields", "settings", "song"}` |

It can import these from `kanade`, and nothing else:

| | |
|---|---|
| `ask(at: i32, bytes: i32) -> i32` | asks for something, in JSON such as `{"do": "show", "panel": [...]}`. Gives the length of the answer, or -1 minus the length of an error |
| `take(at: i32)` | copies that answer to where you want it |
| `send(at: i32, bytes: i32)` | hands over data for the next question, such as what a file should hold |

Written by hand, in the WebAssembly text format, a whole node looks like this:

```wat
;; An extension written by hand: makes its input as loud as `by` says.
(module (memory (export "memory") 1)
    (data (i32.const 0) "{\"name\":\"twice\",\"about\":\"Louder\",\"inputs\":[{\"name\":\"input\",\"low\":-1},{\"name\":\"by\",\"value\":2,\"high\":4}]}\00")
    (func (export "about") (result i32) i32.const 0)
    (func (export "inputs") (result i32) i32.const 1024)
    (func (export "outputs") (result i32) i32.const 4096)
    (func (export "run") (param $voice i32) (param $n i32) (local $i i32)
        (loop $l
            (f32.store (i32.add (i32.const 4096) (local.get $i)) (f32.mul (f32.load (i32.add (i32.const 1024) (local.get $i))) (f32.load (i32.add (i32.const 1152) (local.get $i)))))
            (local.set $i (i32.add (local.get $i) (i32.const 4)))
            (br_if $l (i32.lt_s (local.get $i) (i32.mul (local.get $n) (i32.const 4)))))))
```

Kanade takes this text as it is. An assistant can write a new node that way in the middle of a song, with the tool `extensions`.
