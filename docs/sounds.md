# Sounds and plugins

The **Browser** holds everything that can make or change sound. Double-click an instrument to add a track with it, or drag it onto a track to replace its sound. Search looks through all of it at once.

## Without buying anything

- **Ready-made sounds**: over 70 instruments and a dozen effects come with Kanade, from koto and choir to taiko and footsteps. Click one to hear it. Search by name, mood or use: `calm`, `battle`, `japanese`, `loop`. They are calculated, not recorded, so there is nothing to download and no licence to think about.
- **[The sound editor](sound-editor.md)**: change any of them, or build your own from boxes and wires.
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

## FL Studio's instruments (Windows)

If FL Studio is installed together with its VST plugin, its instruments appear in the group **FL Studio**: Sytrus, Harmor, FLEX, FL Keys and others, with their ready-made sounds. Search for something like `sytrus pad` to see them.

This was tried with FL Studio 2024. The instruments only run inside FL Studio, so Kanade starts it unseen as a plugin and hands it the sound you chose. Three things to know:

- Each such track runs one FL Studio, which takes a few seconds to load and some memory. *Freeze* a track to save both.
- FL Studio always uses the sample rate from its own audio settings. Kanade converts it, so everything stays in tune.
- To turn the knobs, open the plugin's window and press the button with the fruit. FL Studio then shows itself.

Samplers that are empty until they get a recording (DirectWave, Slicex, Fruity Granulizer) are left out, since Kanade does this itself.

## Licences

Before you publish music, look at *File > Where the sounds come from*. Kanade reads licence files that lie beside your sounds, warns about unknown ones, and writes a list of credits.
