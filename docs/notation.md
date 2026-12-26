# Notes as text

A short way to write music, for assistants, scripts and anyone who likes to type. The tool `pattern_write` takes it, and `pattern_read` gives it back.

## Melodies

```
D5:1.5 E5:.5 | F5 r:2 A5@110 [D4 F4 A4]:4
```

| | |
|---|---|
| `D5` | a note. `C4` is middle C, `C#4` and `Db4` are the key above it |
| `:1.5` | its length in beats, kept until changed |
| `@110` | how strongly it is played, from 1 to 127, for this note only |
| `r` | a rest |
| `[D4 F4 A4]` | notes that sound together |
| `\|` | a line for the eye, without meaning |

### Pitch that moves

| | |
|---|---|
| `~E5` | goes on from the note before in one breath, sliding to E5 |
| `D5<-2` | slides in from two semitones below |
| `D5>-1` | falls away at its end |
| `D5:2%30` | wavers by 30 hundredths of a semitone |
| `<-2/.5` | the same slide, taking half a beat |
| `%30/1/6` | wavering that begins after one beat, 6 times a second |

## Chords

```
Am F C G/B
```

One chord per bar, unless you say otherwise. A style decides how they are played: `held`, `pulse`, `offbeat`, `waltz`, `broken`, `rocking`, `wave`, `roll`, `shimmer`, `strum` or `bass`. Voices move by small steps, as a player's hand would.

## Drums

One line for each sound, one character per step, a step being a quarter of a beat:

```
C2: X...x...X...x...
D2: ....X.......X..o
```

`X` is an accent, `x` normal, `o` soft and `.` nothing.
