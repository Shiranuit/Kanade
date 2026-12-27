# The window

Every part of the window can be dragged somewhere else, put behind another as a tab, or given a window of its own. The *View* menu brings back what you have closed, or arranges everything as at first.

## Tracks and clips

Each track has one sound, one volume (the slider), its own effects, and buttons for silence (**M**) and for hearing it alone (**S**). A track holds patterns for its instrument, or recordings. Recordings can be cut, trimmed, turned round, retuned, and can have effects of their own.

**Shared tracks** only collect sound from others. A reverb that several instruments use belongs on one. Everything ends in **Master**.

## Notes

In the piano roll, notes of other tracks show faintly behind yours. *Slides* lets notes slide into each other, fall away, waver or swell, in every instrument. *Perform* plays your notes like a person would, a wind player, a violinist or a drummer: phrases swell and end, strokes differ in strength, and no two slides are alike. Click again for another way of playing. *Fit to key* moves notes into the scale. Below the notes you set how strongly each is played, and how loudness swells over the whole pattern.

## Mixing without measuring by eye

All of these are in the *File* menu:

- **Balance the tracks** listens to each track alone. Pull tracks to where you want them: louder or softer, nearer or further away. Kanade sets volume and echo. **What hides what?** shows how much of each track disappears under the others, and where.
- **Section by section** shows how the song moves, so you can see whether the climax really is one.
- **Check the song** (F9) lists faults and leads you to them.
- **Your tune**, in the *Helper*, describes the melody in the piano roll as a line: its range, its highest moment, how it moves and what returns in it. Beside another one it says whether the two really differ, in any key.
- **Compare with another piece** puts loudness, width and tone beside a recording you like. It only measures, and copies nothing.
- **Where the sounds come from** lists makers and licences, and writes the credits.

The *Sound* panel can also listen to a single instrument and say what a listener would notice: out of tune, uneven, late, wavering. *Soft and hard* shows whether it answers to how it is played, and stays itself from low to high. *Compare...* puts it beside a recording of the real instrument and says what would bring it closer. *Tune*, *Even out* and *Speak at once* put recordings right.

Built-in effects: EQ, compressor, limiter, reverb, delay, saturator, chorus and stereo width.

## Sections, layers and scenes

- **Markers** divide a song into **sections**, such as intro, verse and ending. Sections can repeat, and can be played in another order without copying anything.
- **Layers** are groups of tracks with one volume, such as rhythm, melody and voices.
- **Scenes** remember which layers play and how loud, such as *calm* or *full*. Switch between them while the song plays, or write a run of scenes.

## Trying things

- **Ideas from your assistant** open in a panel of their own. Switch every change on and off in your song, then keep what you like. [More](assistants.md#working-together)
- **Versions** keep the song as it is now. Compare two at the same loudness, or go back.
- **Alternatives** are several ideas for the same place. Only the chosen one is heard.
- **Undo** (Ctrl+Z) goes back step by step, for your changes and those of assistants.

## Songs that belong together

A **collection** is a folder of songs that share melodies, sounds, style sheets and export recipes: an album, a film, a game. Kanade says which songs go well after one another, and exports all that have changed in one go.

## Files

A `.kanade` file holds the whole song. You can also save a song as a folder of readable text, with one file per track and pattern, to keep in git. Unsaved work is kept as a copy and offered again after a crash.

## When a large song stutters

Once a song needs much of the computer, Kanade keeps the sound of tracks that nobody changes on disk and plays it from there. The track you have chosen always plays itself. *Settings > Kept sounds* says when this happens, in which folder and with how much space. For tracks with plugins, tick the box there, or freeze them one by one.

*Settings > Performance* has more that helps: more **processor cores for listening**, a safer **response**, and the **samples per second**. Kanade calculates 48,000 of them, which holds everything people can hear, whatever your sound card is set to. 96,000 needs about twice the processor time. Exports are not affected: they never stutter, and have their own choice.

## Extensions

The *View* menu lists the panels of [extensions](extensions.md), such as the **Sound finder**. The first time, a panel asks what it may do; untick what you do not want. Then it is a part of the window like all others: drag it where you like, or give it a window of its own.

Under *Settings > Extensions* each has a page with its own settings, and with what it may do. A program that one has fetched waits there until you start it or forget it.

## Shortcuts

| Key | What it does |
|---|---|
| Space | Play or stop. In the piano roll, only the pattern |
| Home | Back to the beginning |
| Ctrl+Z, Ctrl+Y | Undo, redo |
| Ctrl+N, Ctrl+O, Ctrl+W | New song, open, close |
| Ctrl+S, Ctrl+Shift+S | Save, save as |
| Ctrl+E | Export |
| Ctrl+, | Settings |
| F4 | [Sound editor](sound-editor.md) |
| F5, F6, F7, F8 | Piano roll, mixer, sound, layers |
| F9 | Check the song |

| On the song | |
|---|---|
| Double-click | Add a part, or open one |
| C | Cut the clip under the mouse |
| Ctrl+D | Repeat after |
| Drag an edge | Shorten or lengthen a clip |
| Shift+drag | Choose a stretch, to comment on it or cut it out |
| M, Delete | Mute, remove |
| Alt+wheel | Taller or flatter tracks |

| In the piano roll | |
|---|---|
| Click, right-click | Add a note, remove one |
| Ctrl+drag | Choose notes |
| Arrow up, down | Move them by one key, with Shift by an octave |

| On knobs and sliders | |
|---|---|
| Drag up or down | Change, with Shift more finely |
| Double-click | Back to where it started |
| Right-click | Type a value |
