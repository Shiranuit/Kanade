# The sound editor

Build a sound from boxes and wires, and hear every change while a note plays. Open it with **F4**, or from the *Sound* panel.

![A bowed string in the sound editor](sound-editor.png)

Sound runs from left to right: from *The note* through the boxes to *What you hear*. Each box shows what comes out of it.

## Begin

- **Open a ready-made one.** Every instrument in the browser under *Keys*, *Winds*, *Pads* and so on is made of boxes. Click one to hear it, double-click to add a track with it, press F4, and see how it is done.
- **Turn the synth into boxes.** On a track with the Kanade synth, the editor offers this. It sounds the same.
- **Start small.** *New sound from boxes...* in the browser gives you a tone, a filter and a knob.

Then press *Hold* and a key at the bottom. The note goes on while you work.

## Boxes and wires

| | |
|---|---|
| Double-click the canvas | Add a box. Type to search, Enter takes the first |
| Drag from a dot on the right | Connect it. Dropped on nothing, it offers a new box |
| Drop on something connected | Asks whether to mix both, let one control the other, or replace |
| Drag a dot on the left away | Take the wire out |
| Right-click a wire | Take it away |
| Drag a value sideways | Change it, with Shift more finely |
| Click a value | Type a number, or a [calculation](scripts.md#sounds-of-your-own) such as `hz * 2` |
| Double-click a title | Rename the box |
| Drag over the canvas | Choose all boxes in the frame, with Shift more of them |
| Shift+click | Add a box to the choice, or take it out |
| Ctrl+C, Ctrl+X, Ctrl+V | Copy, cut and paste boxes with the wires between them, also **into another sound** |
| Ctrl+D, Delete, Ctrl+A | Duplicate, remove, choose all |
| Wheel, drag with the right or middle button | Larger or smaller, move around |

Drop a recording from the browser on the canvas, and it becomes a box that plays it.

## Change a copy

What you change belongs to your track. The sound in the browser stays as it is.

- *Duplicate* at the top makes a second track with the same sound, to try something without touching the first. A right-click on any track offers it too, for every kind of instrument.
- A right-click on a ready-made sound offers *Change a copy of it...*.
- *Keep...* puts your version into the browser.

Boxes pasted into another sound keep the wires between them. Wires that came from boxes left behind are taken out, because a box of the same name may be something else there.

## What the boxes do

**Tones**: a plain wave, a stack of many waves for wide sounds, a wave that changes its colour, and noise.

**Things that sound**: a string to pluck, a bowed string, a pipe to blow into, and metal or skin to strike. They are calculated the way they move in nature. A string and metal need something that sets them in motion: a very short noise does it.

**Recordings**: *Real instrument* plays one that was recorded note by note, such as a violin, a flute or a string orchestra. It follows slides and vibrato like any other sound. Or play a single recording, or cut it into a cloud of tiny grains.

**Change a sound**: filter, the warm filter of the first synthesizers, the wooden body of an instrument, tone balance (deep, warm, middle, clear, air), vowels, echo.

**Movement**: an envelope begins with each note. Random values, *Slow* and *Loudness* steer other boxes.

**Calculate**: a formula, or a knob. Knobs also appear in the *Sound* panel, and curves in the song can move them.

**Extensions**: boxes that others have written. See [Extensions](extensions.md).

## Effects

*+ Effect* makes one for the track, which begins with the sound that comes in. It has the same boxes, except for envelopes, since it knows no notes.

## Keep it

*Keep...* puts a sound into the browser for all your songs. *As text* shows the same sound as text, to send to somebody or to keep in git.

## Making it sound alive

- **Uneven overtones.** Send a string through a *body*, and give it a place where it is plucked (`at`): near the end it is thin and bright, in the middle round.
- **A colour that moves.** Let an envelope, a drift or the strength of the note move the filter or `bright`. The times of an envelope can be calculated too: `0.1 - velocity * 0.08` makes soft notes begin softly.
- **A place.** Instruments have a *room* in the box "What you hear". Without one, everything sounds electronic.

*Compare...* in the *Sound* panel plays the note of a recording on your instrument and lists what differs, the most audible first, with the box to change.
