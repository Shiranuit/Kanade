# Assistants

Kanade speaks [MCP](https://modelcontextprotocol.io), so an AI assistant can work on your songs. What you can do in the window, it can do too.

## Connect

Open *Settings > Assistants* and press **Connect** beside yours. Kanade adds itself to that assistant's settings and changes nothing else in them. **Disconnect** takes it out again.

| Assistant | Afterwards | By hand, in a terminal |
|---|---|---|
| Claude Code | New sessions have it. In an open one, type `/mcp` | `claude mcp add --scope user kanade -- "C:/path/to/kanade.exe" mcp` |
| Codex (app, command line, editor extension) | Restart Codex | `codex mcp add kanade -- "C:/path/to/kanade.exe" mcp` |
| Antigravity (app, editor, command line) | Restart Antigravity | `agy mcp add kanade -- "C:/path/to/kanade.exe" mcp` |

For any other program that speaks MCP, the command is `kanade` with the argument `mcp`. *Settings* shows all of these with the right path, ready to copy.

- The assistant joins the Kanade that is running, and sees the same songs as you.
- If none is running, the first tool it uses opens one. Starting a session alone does not.
- `kanade mcp --no-window` works without a window.
- `--wait 300` says that the program lets a tool wait for you for 300 seconds. **Connect** sets this for Codex, with the longer `tool_timeout_sec` it needs, and for Antigravity. Without it, waiting ends after 50 seconds and the assistant waits again. Claude Code needs nothing.
- Everything stays on your computer, in a private channel. Nothing is opened to the network.

Several assistants can work at once, on different songs or on the same one.

**What they ask you.** Whether an assistant asks before it uses a tool is a setting of that assistant. Kanade tells it which tools only look, which make changes you can undo, and which do more, such as writing over a file or recording. Codex asks you only about the last kind; when it runs unattended (`codex exec`), it refuses them unless its settings hold `default_tools_approval_mode = "approve"` for Kanade. Antigravity asks about every tool until you allow it `mcp(kanade/*)`.

## Working together

**Ideas to choose from.** Ask for them: "Give me three ideas for a bass here". The assistant makes each beside your song, and the *Ideas* panel opens with a switch for every single change: a new track, new notes, an effect, a level, a track that is muted or removed.

- **Everything starts disabled**, so your song sounds as before. Enable a change, and it plays in your song, also while it is playing. You can mix changes of several ideas. If two cannot go together, such as two levels for one track, the first is disabled and the panel says so.
- **You see what you hear.** In the song, new tracks and notes are outlined in green, what goes is struck out in red, and the head of each track says what is different. The line above the song tells how many changes are enabled. *Disable all* and *Enable them again* let you compare.
- **Look at a proposed track** as at any other: click it, and the piano roll, the mixer and the sound panels show it. *S* lets you hear it alone, and *Play* in the piano roll repeats just its notes. What you change there changes the idea, not your song, and the assistant is told.
- **Knobs and sounds show what you hear.** While a new sound, level or effect setting is enabled, the panels show it. Disable it, and they show the one in your song.
- In the piano roll, enable an idea's notes, then click a single one to disable only that.
- **Comment** on one idea, or on all of it.
- **Not convinced yet?** *Send comments* keeps nothing and loses nothing. The assistant answers with more ideas beside the first ones, as often as you like.
- **Decided?** *Keep changes* puts what is enabled into your song, as one step you can undo. The rest is dismissed, and the assistant is told what you kept and what you wrote.

Until you keep them, changes are never saved or exported with your song.

**"This" and "here".** The assistant can see what you have chosen in the window: notes, clips, a stretch, a track. So "make this warmer" is enough.

**Waiting for you.** After offering something, an assistant can wait: the top of the window says so. It goes on as soon as you send comments, decide on its ideas or write a comment in the song. If it has stopped waiting, it learns your answer when you next write to it, since a program cannot wake an assistant by itself.

**Comments.** Choose some notes or a stretch of a track and write what should change: "warmer", "this enters too early". The assistant finds the comment with the notes it is about, does the work and answers in the thread. You close it.

**Undo.** Every change is a step in the history, with the name of who made it.

**Asking first.** Assistants change songs directly unless they offer ideas. If you would rather decide every time, turn on *Assistants ask me first* in the *Ideas* panel. All their work then waits for you there in the same way.

**Recording** starts only when you have asked for it, and the window always shows it.

## Good requests

> Write a calm village theme in D minor, about a minute long: a flute with long notes over strings. Check it, and tell me what you would improve.

> Give me three ideas for what the strings do in the chosen bars, and wait until I pick one.

> Read my comments in this song and do what they ask.

> Compare this song with the file on my desktop. Where does ours sound different?

## The tools

Assistants learn the details by themselves. This list shows what is possible.

| For | Tools |
|---|---|
| Songs | `song_create` `song_open` `song_save` `song_close` `songs_list` `song_read` `song_change` `history` |
| Tracks | `track_add` `track_change` `layer_change` |
| Notes | `pattern_write` `pattern_read` `pattern_shape` `midi_import` `midi_export` |
| Placing | `clips_place` `clips_change` `automation_set` `section_order` |
| Composing | `compose` `harmony` `tune_look` |
| Sounds | `sounds_find` `sound_try` `sound_keep` `origins` `plugins_list` `plugin_params` `plugin_set` `plugin_window` |
| Building sounds | `patch_look` `patch_change` |
| [Extensions](extensions.md), such as one that finds free sounds | `extensions` |
| Real instruments, as a free download | [`instruments`](sounds.md#real-instruments) |
| Trained networks, such as one that hears notes | [`models`](models.md) |
| Mixing | `effect_add` `effect_change` `balance` |
| Listening | `listen` `check` `compare` `sections_listen` `covered` `playback` `record` |
| Ideas | `proposal` `alternatives` `version` |
| Scenes | `scene_change` `scene_run` |
| Collections | `collection` `collection_change` `collection_place` `collection_export` |
| Together | `wait_for_user` `user_focus` `comments_read` `comment_write` `show` |
| Export and more | `export` `script` `jobs` `settings` |

**Panels of extensions** are text for an assistant: it opens one with `extensions`, fills in its fields and presses its buttons. So "find me a deep gong I may sell in a game" works with the Sound finder. It can also allow an extension what it wants, unless you turn that off under *Settings > Extensions*. It never sees your keys, and can never start a program that was fetched.

Any tool can run in the background: it answers at once with a job number for `jobs`.

## A skill for composing

[`skills/composing-with-kanade`](../skills/composing-with-kanade/SKILL.md) tells an assistant how to plan a piece, write a tune, use Japanese scales, build a string section and make a synthetic instrument convincing, with the studies behind it. Copy the folder to `~/.claude/skills` for Claude Code, `~/.agents/skills` for Codex, or `~/.gemini/config/skills` for Antigravity.
