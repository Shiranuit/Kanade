# Scripts

A script is a small program in [Luau](https://luau.org). It can do everything an assistant can: change many notes at once, calculate curves, export a song in five keys, or build a new instrument. Open *View > Scripts*. Several scripts come with Kanade, to use and to learn from.

- One run is **one step to undo**. If a script fails, the song stays as it was.
- The same script with the same seed gives **the same result**, also with `math.random`.
- Scripts can only reach files if you allow it, and never the network.
- They work on songs. They never run while sound is calculated, so they cannot make it stutter.

## An example

```lua
-- Lets a track grow louder and fall again.
-- @track = ""  The track
-- @to = 16  Where it ends, in beats
local points = kanade.curve(0, args.to, 0.5, function(x)
	return -18 + 18 * math.sin(math.pi * x)
end)
kanade.automation_set{ what = "track_gain", of = args.track, points = points }
return "Done"
```

The first lines say what it does. Each `-- @name = value  explanation` becomes a field in the window, and `args.name` in the script.

## What a script can use

| | |
|---|---|
| `kanade.track_add{ … }` and all other [tools](assistants.md#the-tools) | the same names and arguments. They return a text, and the number of what was made |
| `kanade.song()` | the whole song as a table |
| `kanade.set(song)` | puts it back, changed |
| `kanade.curve(from, to, step, f)` | points for a curve. `f` gets the place from 0 to 1, and the beat |
| `kanade.pitch("C4")`, `kanade.name(60)` | from names to numbers and back |
| `kanade.use("Name")` | what another script returns, to share functions |
| `kanade.tell(0.5)` | how far it is, for the progress bar |
| `args`, `seed` | what it was given |

A failing tool ends the script, unless you catch it with `pcall`. A script may calculate for 20 seconds without using a tool.

## Sounds of your own

A **patch** is an instrument or an effect made of small parts that feed each other. The [sound editor](sound-editor.md) shows it as boxes and wires. This one is a bell:

```lua
kanade.track_add{ name = "Bell", kind = "patch", patch = {
	name = "Bell",
	knobs = {
		{ name = "metal", value = 0.4, low = 0, high = 1 },
	},
	parts = {
		{ name = "ring", part = "envelope", attack = 0.001, decay = 2.4, sustain = 0, release = 1.6 },
		{ name = "sway", part = "wave", shape = "sine", hz = "hz * 3.53" },
		{ name = "tone", part = "wave", shape = "sine", hz = "hz", turn = "sway * ring * metal" },
	},
	out = "tone * ring * velocity",
} }
```

Every input is a number or a formula. A formula can use the names of parts and knobs.

| Part | Inputs | What it gives |
|---|---|---|
| `wave` | `shape` (`sine`, `triangle`, `saw`, `square`), `hz`, `turn` | a tone from -1 to 1 |
| `noise` | | hiss |
| `random` | `hz` | a new value, that many times a second |
| `envelope` | `attack`, `decay`, `sustain`, `release` | 0 to 1, begins with each note |
| `filter` | `shape` (`low`, `high`, `band`), `input`, `hz`, `resonance` | a part of the sound |
| `delay` | `input`, `seconds`, `feedback`, `damping`, `longest` | an echo, or a string if it is very short |
| `slow` | `input`, `seconds` | follows without jumps |
| `level` | `input`, `attack`, `release` | how loud something is |
| `value` | `value` | a name for a calculation |
| `stack` | `shape`, `hz`, `voices`, `spread`, `width` | many waves side by side |
| `table` | `table` (`bright`, `organ`, `voice`, `glass`, `reed`, `hollow`, or rows of overtones) or `file`, `hz`, `place` | a tone whose colour moves with `place` |
| `string` | `input`, `hz`, `ring`, `bright`, `stiff` | a string. A short noise at `input` plucks it |
| `bow` | `hz`, `speed`, `force`, `bright` | a string under a bow |
| `pipe` | `shape` (`open`, `closed`), `hz`, `breath`, `bright`, `air` | a flute or a clarinet |
| `metal` | `shape` (`bar`, `bell`, `bowl`, `plate`, `gong`, `drum`, and `tuned` and `xylo` for bars of a marimba and a xylophone), `input`, `hz`, `ring`, `bright` | what rings when `input` strikes it |
| `vowel` | `input`, `place`, `size` | a mouth: a is 0, e 1, i 2, o 3, u 4 |
| `recording` | `file`, `speed`, `begin`, `again` | a sound file |
| `grains` | `file`, `place`, `speed`, `size`, `many`, `scatter`, `width` | a cloud of pieces from a sound file |
| `extension` | `extension` (its name), `inputs` | [sound maths from others](extensions.md) |

`stack`, `recording` and `grains` are stereo: use `name.left` and `name.right`. A `knob` is no part, but stands under `knobs`.

Instruments know `hz`, `pitch`, `velocity` and `gate`; effects know `left`, `right` and `input`; both know `beat`, `bpm` and `time`. The functions are `sin cos tanh abs sqrt floor fract db up note min max clamp mix`.

With `right` beside `out`, a patch is stereo. With `effect_add{ effect = "patch", … }` it works on the sound of a track.
