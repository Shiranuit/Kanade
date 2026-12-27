---
name: composing-with-kanade
description: How to compose music and design instruments with the Kanade MCP tools so that they sound alive - planning a piece, writing a tune, Japanese scales, building a string section, placing instruments near and far, and making a synthetic instrument convincing. Use it when making or improving a song, theme, sound or instrument in Kanade.
---

# Composing and designing sounds with Kanade

Kanade's tools measure and change things. This is what to do with them. Findings from studies name their source at the
end; everything else is working experience and may be overruled by what the user hears. **The user's ears decide.** No
measurement, and no model that listens, can say that something is beautiful.

## A piece

1. Ask what it is for and what it should tell. Write three to five scenes down before any note: place, feeling, who is there,
   what changes. Give each its own instruments, register and density.
2. Write the main tune first, alone, and let the user hear it. Everything else serves it.
3. A climax needs something new: a new tune or an answer to the first, not the same one louder.
4. Layers have places. One leads and is near; one or two answer; the rest is far, softer, with more shared room. Use
   `balance` for that, `sections_listen` to see that scenes really differ, `check` for faults.
5. Leave rests. A tune that breathes is remembered as calm, one without gaps as busy.
6. When the notes of a part are right, `pattern_shape` with `perform`. A listening model kept naming the same fault in a piece
   without it: every stroke equally hard, every slide the same. Write the few bends that carry meaning yourself.
7. Accompaniment sounds decorative when it fills every gap. Take out a third of it, above all where the tune changes note, and
   let one low voice answer in the rests.
8. Arrive at the full orchestra once. Before that, hold back the highest octave, the cymbal and half of the drum strokes.

## Together with the user

- Where taste decides, do not guess: offer two to four ideas with `proposal` and use `wait_for_user`. Ideas should differ in what
  they do (another register, rhythm, instrument or silence), not in small amounts. Name each after what one hears, such as "Low
  drone", and say in one sentence what it is for.
- Keep an idea small enough to judge at one hearing: one part, or one place. Try each with `listen` before you say `ready`.
- The user switches single changes on and off and can mix ideas, so make each change worth hearing by itself, and leave out side
  changes that serve nothing. An idea may also take away: mute or remove a track, thin out notes, make something quieter.
- Take the answer as direction. "Too busy" about one idea holds for the next ones as well. When they send comments, nothing is
  decided: answer a question with `say`, then offer new ideas beside the old ones, with new names. If they liked one, begin
  from it (`from`) and vary one thing in each. Do not change an idea they are trying.
- When they decide, you hear what is in the song now and what was dismissed. Go on from there.
- When they say "this" or "here", look at `user_focus` before you ask. If nothing is chosen, ask.
- What they wrote themselves stays theirs: build around it, and offer a change to it as an idea.
- Do not wait after every small step. Offer a choice where it changes the piece, and do the rest.

## A tune

- Long notes on what matters, short ones on the way there. One highest point, reached once.
- State an idea, repeat it, change its end. Two themes should differ in direction, rhythm and register, not only in notes.
- `tune_look` shows a tune as a line: range, the place of its highest note, steps and leaps, phrases, and which figures
  return. Put another theme beside it: two themes meant to differ should be no more alike than by chance in steps and
  rhythm, and lie in different registers. The limits come from tunes made by chance in one scale, not from listeners.
- In pop songs, those that stick had a familiar overall outline with unusual steps in between [1]. With three such features
  a program told sticky tunes from others in 62.5 % of cases, where guessing gives 50 %: a hint, not a recipe. It was not
  tested on instrumental music.

## Japanese colour

Koizumi describes many Japanese melodies by *nuclear tones*: stable notes a fourth apart, which attract the notes around them. Often
there is a pair of equal poles instead of one home note [2]. Between two of them lies one moving note, and its place gives the
colour. In semitones from the lower one [3]:

| Name | Steps | From D | Colour (a first idea) |
|---|---|---|---|
| min'yo | 3 + 2 | D F G | folk song, open |
| miyako-bushi | 1 + 4 | D Eb G | dark, longing |
| ritsu | 2 + 3 | D E G | courtly, calm |
| ryukyu | 4 + 1 | D F# G | bright, southern |

Two of them, a whole tone apart, make an octave: miyako-bushi on D and on A gives D Eb G A Bb D.

- Let phrases circle a nuclear tone and rest there. To move to the other pole, make it clear, with a leap or a long note.
- Sung lines go mostly by step; instruments may leap by octaves without leaving their pole [2].
- Fifths, single notes and drones suit it better than full chords. Rich harmony makes it film music, which may be wanted.
- Slides, slow vibrato that begins late, and silence carry as much as the scale does.
- A glide on every note sounds like a theremin. Keep slides for the notes that matter, let the others follow in one breath
  (`~`), and let long notes open and let go: `D5:4^6`. `pattern_shape` with `perform` does this by itself.
- Leave a pause open instead of decorating it. Where a flute sings over strings, let the strings sink rather than raising the flute.
- Never copy a tune the user likes: measure its balance with `compare`, nothing more. The model `beat-this` finds its tempo
  and bars, and `demucs` takes its drums and bass apart. `models` fetches them (86 and 304 MB).
- Missing a sound? `extensions` with `panel` "sound_finder" searches Freesound (with the user's key) and Wikimedia Commons
  for sounds that may be used in games, and has four free sampled libraries. Take CC0 first; CC BY needs the maker in the credits.
- When the user hums or plays an idea of their own, `models` with `basic-pitch` writes it down with its slides.

## A string section

- Four violins were called an ensemble by 78 % of listeners when heard closely, three by only 35 %. Beyond about six nobody
  counts any more [4]. So layer at least four players; more help.
- Players begin 20 to 50 ms apart [5]. With nine violins their pitches spread by 5 to 13 cents, depending on the note. Six players
  who spread a little more were called an ensemble less often than four, and the authors suspect their tuning [4]. So vary
  beginnings generously and pitch little.
- Vary each player on its own. One chorus effect over a single violin is not a section.
- High instruments that begin before the low ones were liked least. Low ones 20 ms before the middle and 40 ms before the
  high ones pleased 31 of 39 listeners most in one hall; in the other it was no better than all together [5].

## A convincing instrument

What listeners notice when it is taken away, most noticeable first [6]:

1. how unevenly strong neighbouring overtones are,
2. how their mixture changes during the note,
3. that the pitch moves at all,
4. overtones that are not exact multiples,
5. tiny quick movements of pitch, and last those of loudness.

For an instrument people know, begin with a recorded one: strings, winds, brass, piano, organ and percussion are recordings, most of them in several ways of playing
(`Trumpet, short`, `Trumpet, muted`), so change the instrument with the music. `instruments` with `look` tells what is on the keys of percussion,
and the node `played` puts them into sounds of your own. They are not part of Kanade: look with the tool `instruments` whether they are here. If not,
`fetch` asks the user in the window, who decides. Do not go on with a silent track or a poor stand-in without telling them. Calculated nodes alone rarely pass for a violin, a flute or a voice.
Some instruments, such as a koto or a banjo, are in neither place. Look for a plugin (`plugins_list`) or the user's own recordings, or choose another instrument and say so.

For calculated sounds, spend effort in that order:

- Uneven overtones: a `body` node, and `at` on a `string` (where it is plucked).
- Changing colour: an `envelope` or `drift` on a filter, on `bright` or on the pressure; high overtones that die sooner; strength
  that opens the sound. Envelope times may be formulas, such as `0.1 - velocity * 0.08`.
- Then vibrato that begins late, a little noise of hair, breath or finger, and a `room`: dry sounds seem electronic.

Work with a recording: `sound_try` with `beside` plays the same note and lists what differs, the most audible first, with the
node to change. Change one thing, listen again, and test soft and strong, low and high notes. When a listener is asked, play
versions without names, in changing order, more than once: single verdicts scatter widely.

- `sound_try` with `react` plays it softly and hard, from low to high. Most played instruments get louder and brighter
  together; organs, harpsichords and many synths do not, and need not.

## Sources

1. Jakubowski, Finkel, Stewart, Müllensiefen: Dissecting an earworm (2017), https://research.gold.ac.uk/19405
2. Koizumi on nuclear tones, translated by Hynes-Tawa (2024), https://mtosmt.org/issues/mto.24.30.4/mto.24.30.4.hynestawa.html
3. Step patterns of Japanese folk song after Koizumi, in a paper of 1979: https://www.ijcai.org/Proceedings/1979/0138.pdf
4. Ioannou, Kob: Blending of sound in a string ensemble (2019), https://www.pub.dega-akustik.de/ISMA2019/data/articles/000093.pdf
5. Tahvanainen, Haapaniemi, Pätynen, Lokki: Asynchrony between orchestral instrument groups (2015), https://viennatalk2015.mdw.ac.at/proceedings/ViennaTalk2015_submission_55.pdf
6. McAdams, Beauchamp, Meneguzzi: Discrimination of simplified instrument sounds (1999), https://mcgill.ca/mpcl/files/mpcl/mcadams_1999_jasa.pdf
