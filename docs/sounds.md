# Sounds and plugins

The **Browser** holds everything that can make or change sound. Double-click an instrument to add a track with it, or drag it onto a track to replace its sound. Search looks through all of it at once.

## Real instruments

A violin, a flute or a piano sounds right only when it was recorded, note by note. Such recordings are large, so none comes with Kanade. It asks once, at the first start, whether it may download them, and you find them later under *Settings > Sound sources*, or by clicking a faint sound in the browser.

| Collection | Instruments | Download |
| --- | --- | --- |
| [VSCO 2 Community Edition](https://github.com/sgossner/VSCO-2-CE) | A whole orchestra, 77 instruments: violin, violins, violas, cellos and double bass, each bowed, short, plucked and trembling; flute, piccolo, oboe, clarinet and bassoon; horn, trumpet, trombones and tuba, some of them muted; harp, two pianos, pipe organ; marimba, xylophone, glockenspiel, chimes, timpani; and drums, cymbals, gongs, woods and oddities | 2.3 GB |
| [Versilian Community Sample Library](https://github.com/sgossner/VCSL) | 14 rarer ones: ocarinas, recorders, saxophone, harmonica, harpsichord, kalimba, dan tranh, psaltery, strumstick | 4.0 GB |

Each collection has a place of its own in the browser, sorted into strings, winds, brass, keys and percussion. Percussion has another thing on every key: the piano roll shows its name when you point at a key, and writes it on the notes.

Both were made by Versilian Studios and are CC0: you may use them in anything, without naming anyone. Kanade reads the makers' own archive from GitHub while it arrives, tunes and trims what it needs, and keeps only the finished instruments, 210 MB of them for the orchestra. If the download breaks off, those that are finished stay, but the archive has to be read again from its beginning. If you have downloaded the zip yourself, choose it with *I have the zip...*.

Kanade does not have every instrument. Where neither these collections nor a calculation comes close to the real one, such as a koto, a banjo or a singing voice, it offers none rather than a poor copy. For those, use a [plugin](#plugins-windows), a SoundFont or recordings of your own.

Assistants use the tool `instruments`. They can ask for a download, but only you can agree to it. A song that uses an instrument that is not on your computer says so, and starts to sound as soon as it is there.

## Without buying anything

- **Ready-made sounds**: calculated ones, such as synths, pads, drums and magic, which come with Kanade, and real instruments, which need [free recordings](#real-instruments). Click one to hear it. Search by name, mood or use: `calm`, `battle`, `japanese`, `loop`.
- **[The sound editor](sound-editor.md)**: change any of them, or build your own from nodes and wires.
- **Kanade synth**: ready at once, with a panel that explains itself.
- **SoundFonts** (`.sf2`): one file with many instruments. Free ones are easy to find.
- **Folders of recordings.** Give Kanade a folder with one file per note, and it becomes an instrument. The notes are read from the file names, such as `Koto_D4.wav`. Marks for strength are understood too: `pp`, `mf`, `ff`, or `v1`, `v2`.
- **A single recording.** Kanade recognizes its note and spreads it over the keyboard.
- **Drum kits**: several files, one for each key.
- **Your own recordings**, from a microphone or from what the computer plays.

Recordings can be WAV, AIFF, FLAC, OGG, MP3, M4A or AAC.

## Plugins (Windows)

Kanade finds VST3 and 64-bit VST2 plugins in the usual folders, without loading them, and sorts them by kind. Add other folders under *Settings*. A plugin that exists as both is offered as VST3.

Each plugin runs in a process of its own. If one crashes, your song plays on without it. The plugin's own window opens inside Kanade, in the *Sound* panel.

A 32-bit plugin cannot run in Kanade; it says so when you try.

## FL Studio (Windows)

If you have FL Studio, Kanade uses what comes with it. Nothing is copied, and you can leave out either part under *Settings > Sound sources*.

**Its recordings**, thousands of drums, voices and noises, are in the browser under *Your sounds*, in the folder **FL Studio**. Search finds them too. [Its terms](https://image-line.com/image-line-software-eula) apply to them: you may use them in music of your own that adds to them and changes them. A recording by itself, such as a single sound in a game, needs a separate licence from Image-Line, and you may not pass them on. A song's list of makers and licences reminds you when it uses some.

**Its instruments** appear in the group **FL Studio** if its VST plugin is installed too: Sytrus, Harmor, FLEX, FL Keys and others, with their ready-made sounds. Search for something like `sytrus pad` to see them.

This was tried with FL Studio 2024. The instruments only run inside FL Studio, so Kanade starts it unseen as a plugin and hands it the sound you chose. Three things to know:

- Each such track runs one FL Studio, which takes a few seconds to load and some memory. *Freeze* a track to save both.
- FL Studio always uses the sample rate from its own audio settings. Kanade converts it, so everything stays in tune.
- To turn the knobs, open the plugin's window and press the button with the fruit. FL Studio then shows itself.

Samplers that are empty until they get a recording (DirectWave, Slicex, Fruity Granulizer) are left out, since Kanade does this itself.

## Licences

Before you publish music, look at *File > Where the sounds come from*. Kanade reads licence files that lie beside your sounds, warns about unknown ones, and writes a list of credits.
