# Extensions

An extension adds new sound maths: one box for the [sound editor](sound-editor.md), as a small [WebAssembly](https://webassembly.org) program. Two come with Kanade: `fold`, which folds waves for metallic overtones, and `ladder`, a warm filter like those of the first synthesizers.

**Install** one with *+ Box > Install an extension...*, or let an assistant do it. Songs carry the extensions they use, so they sound the same on another computer.

**They are closed in.** An extension gets numbers and gives numbers. It cannot reach files, the network, the clock or other programs. One that calculates for too long, or fails, falls silent, and the song goes on.

## Write one in Rust

The folder [`extensions`](../extensions) has a kit and two examples to copy. This is all of one that makes a sound louder:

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

Each note has its own `Louder`, so it can remember things between calls. A box can have up to 8 inputs. Those called `input`, `hz`, `velocity` and `gate` are connected by themselves when the box is added.

## Write one in anything else

Any language that builds WebAssembly without system functions will do. The program exports:

| | |
|---|---|
| `memory` | its memory, at most 64 MB |
| `about() -> i32` | where its description lies: JSON as above, ending with a zero |
| `inputs() -> i32` | where Kanade writes the inputs: 8 rows of 32 numbers (`f32`) |
| `outputs() -> i32` | where it writes what comes out: one row, or two if it says `"stereo": true` |
| `run(voice: i32, samples: i32)` | works out the next samples, 32 at most |
| `setup(rate: f32, voices: i32)` | if it likes: called once |
| `start(voice: i32)` | if it likes: a new note begins |

It may import nothing. Written by hand, in the WebAssembly text format, a whole one looks like this:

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

Kanade takes this text as it is. An assistant can write a new box that way in the middle of a song, with the tool `extensions`.
