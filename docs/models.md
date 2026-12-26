# Models

Some things are hard to calculate but can be learned: which notes are in a recording, where the beat falls, which sounds belong to the drums. People train neural networks for this and give them away. Kanade can run them as extra tools. They are optional, none comes with Kanade, and they run on your own computer.

**Install** one under *Settings > Models*, or let an assistant do it. **Use** it from there on:

- Right-click a recording in the song, then *Write down its notes*. Hum a tune, and it becomes notes on a new track, with its slides and vibrato.
- Assistants and scripts use the tool `models`, on any sound file or on a part of the song.

| Model | What it does | Size | By | Licence |
|---|---|---|---|---|
| `basic-pitch` | Hears the notes in any sound | 0.2 MB | [Spotify](https://github.com/spotify/basic-pitch) | Apache-2.0 |
| `beat-this` | Finds the beats, the bars and the tempo | 86 MB | [JKU Linz](https://github.com/CPJKU/beat_this), ONNX by [tuneperfect](https://huggingface.co/tuneperfect/beat-this-onnx) | MIT |
| `demucs` | Takes a finished piece apart into drums, bass, voice and the rest | 304 MB | [Meta](https://github.com/facebookresearch/demucs), ONNX by [smank](https://huggingface.co/smank/htdemucs-onnx) | MIT |

`basic-pitch` hears one voice or instrument best. In a whole band it misses notes and invents some, so look its work over. `demucs` was trained on pop songs: it knows no strings or flutes, and calls them "other".

## Adding another

Any model in the ONNX format can be added, by you or by an assistant, with the tool `models`:

```json
{
  "install": "loud-parts",
  "about": "Says how loud each second is",
  "licence": "MIT",
  "files": [{ "name": "model.onnx", "url": "https://example.org/model.onnx", "sum": "its SHA-256, if known" }]
}
```

The answer says what goes into the model and what comes out. Then it needs a short [Luau](scripts.md) script that feeds it, given as `script` together with `run`:

```lua
-- Says how loud each second is.
-- @least = 0.1  Quieter seconds are left out
local RATE = 16000
local sound, count = kanade.sound(RATE)
local loud = {}
for s = 0, count // RATE - 1 do
	local part = buffer.create(RATE * 4)
	buffer.copy(part, 0, sound, s * RATE * 4, RATE * 4)
	local out = kanade.run({ { shape = { 1, RATE }, data = part } })
	local v = buffer.readf32(out[1].data, 0)
	if v >= args.least then table.insert(loud, { second = s, loud = v }) end
	kanade.tell(s * RATE / count)
end
return { loud = loud }
```

| Call | What it does |
|---|---|
| `kanade.sound(rate)` | The sound at that rate, as a buffer of 32-bit numbers, and how many there are |
| `kanade.sound(rate, true)` | Left, right, and how many there are |
| `kanade.run(list, file)` | Runs the model. Each entry has a `shape` and `data`, and `whole = true` if the model wants integers. Returns the same kind of list. `file` is needed only if the model has several |
| `kanade.read(file)` | A text that belongs to the model, such as its list of words |
| `kanade.give(name, rate, left, right)` | Keeps a sound that the model has made, as a WAV file |
| `kanade.tell(x)` | How far it is, from 0 to 1 |

The script returns a table. Its `notes`, a list of `{ start, length, pitch, strength }` with seconds and a strength from 0 to 1, can be written into a song. They may also have `from` and `slide` (semitones, seconds) and `vibrato` and `speed` (hundredths of a semitone, turns per second). Everything else is shown as it is.

## What keeps this safe

- A model is data and cannot start anything. Its script reaches the sound and the model, but no files, no internet and no songs.
- Models are fetched over https only. A file that is not the one its makers published, by its SHA-256, is thrown away.
- Every model says who made it, where it came from and under which licence. Check that the licence allows what you want to do. Some models may only be used for research.
- *Settings > Models* lists all of them and removes them. Assistants may install models unless you turn that off there.
- They use no more processor cores than you allow under *Performance*.

## Which models work

Kanade runs models with [RTen](https://github.com/robertknight/rten), which is built in. It knows most of ONNX, but not all of it, and it calculates on the processor, not on the graphics card. A model that it cannot run is refused when it is installed, with the reason. If that happens, look for a plain export of the same model: files that were optimised for one certain program are the usual cause.
