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
- Everything stays on your computer, in a private channel. Nothing is opened to the network.

Several assistants can work at once, on different songs or on the same one.

**What they ask you.** Whether an assistant asks before it uses a tool is a setting of that assistant. Kanade tells it which tools only look, which make changes you can undo, and which do more, such as writing over a file or recording. Codex asks you only about the last kind; when it runs unattended (`codex exec`), it refuses them unless its settings hold `default_tools_approval_mode = "approve"` for Kanade. Antigravity asks about every tool until you allow it `mcp(kanade/*)`.

## Working together

**Comments.** Choose some notes or a stretch of a track and write what should change: "warmer", "this enters too early". The assistant finds the comment with the notes it is about, does the work and answers in the thread. You close it.

**Undo.** Every change is a step in the history, with the name of who made it.

**Proposals.** Assistants change songs directly. If you would rather decide, turn on *Assistants ask me first* in the *Versions* panel. Their work then waits as a proposal: hear it before and after, and accept or refuse it, also piece by piece.

**Recording** starts only when you have asked for it, and the window always shows it.

## Good requests

> Write a calm village theme in D minor, about a minute long: a flute with long notes over strings. Check it, and tell me what you would improve.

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
| Ideas | `version` `alternatives` `proposal` |
| Scenes | `scene_change` `scene_run` |
| Collections | `collection` `collection_change` `collection_place` `collection_export` |
| Together | `comments_read` `comment_write` `show` |
| Export and more | `export` `script` `jobs` `settings` |

**Panels of extensions** are text for an assistant: it opens one with `extensions`, fills in its fields and presses its buttons. So "find me a deep gong I may sell in a game" works with the Sound finder. It can also allow an extension what it wants, unless you turn that off under *Settings > Extensions*. It never sees your keys, and can never start a program that was fetched.

Any tool can run in the background: it answers at once with a job number for `jobs`.

## A skill for composing

[`skills/composing-with-kanade`](../skills/composing-with-kanade/SKILL.md) tells an assistant how to plan a piece, write a tune, use Japanese scales, build a string section and make a synthetic instrument convincing, with the studies behind it. Copy the folder to `~/.claude/skills` for Claude Code, `~/.agents/skills` for Codex, or `~/.gemini/config/skills` for Antigravity.
