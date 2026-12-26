# Export

Press Ctrl+E. The ending of the file name chooses the format.

| Format | Good for |
|---|---|
| WAV (16, 24, 32 bit) | working on in another program |
| FLAC (16, 24 bit) | the same quality, about half the size |
| OGG | games. Loops without a seam |
| MP3, M4A | sharing (Windows only for now). Cannot loop without a seam |

You can bring a song to a chosen loudness, such as -14 LUFS for streaming. Peaks stay below -1 dB.

## Loops

A normal file lets the last echo ring out after the end. For a loop, choose to lay that echo over the beginning instead. The file then repeats without a step, exact to the sample. The echo can also become a file of its own.

## Layers and tracks

Beside the finished song, Kanade writes:

- **each layer** as a file, with its share of common echoes. All files begin together and are equally long. Added up, they are the song before its last effects. So a game can bring layers in and out.
- **each track** as a file, without shared effects, for mixing elsewhere.

Sections, scenes, runs of scenes and alternatives can be written as files too.

## Recipes

Keep your choices as a **recipe** with the song, and repeat the export in one step. A collection can share recipes, and exports all songs that have changed.

## A description for programs

A `.json` file can go with the sound, so that a game engine or a script knows what it has. It holds, among other things:

| Field | |
|---|---|
| `tempo`, `tempo_changes`, `beats_per_bar`, `key` | |
| `rate`, `samples`, `seconds`, `bars`, `beats` | exact length |
| `loops`, `echo` | whether it repeats, and where the echo is |
| `sections` | name, purpose, and place in bars, beats and samples |
| `exits` | places where the music may be left |
| `files` | each file with what it holds and how loud it is |
| `origins` | makers and licences of the sounds |
| `tags` | your own words |

If your engine wants another form, write a [script](scripts.md) that reshapes it and name it in the export.
