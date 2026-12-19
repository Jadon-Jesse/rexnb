<div align="center">

# ✎ rexnb

**Sticky notes for your [Rex](https://www.superlogical.com/rex) sessions.**

One note per session, a keystroke away, so coming back to a session after an
hour or a week starts with *where was I?* already answered.

[![CI](https://github.com/Jadon-Jesse/rexnb/actions/workflows/ci.yml/badge.svg)](https://github.com/Jadon-Jesse/rexnb/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Jadon-Jesse/rexnb)](https://github.com/Jadon-Jesse/rexnb/releases/latest)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)
[![Vibes](https://img.shields.io/badge/vibes-coded%20%E2%9C%A8-ff69b4)](#disclaimer)

<img src="docs/demo/demo.gif" alt="rexnb: writing a note, marking one done, pasting a long compiler error that folds away, copying it, deleting it and bringing it back" width="720">

</div>

## Features

- **⌘' opens the session's note**, in a small floating pane in the top-right
  of the tab you're in. ⌘' again (or Esc) puts it away, leaving nothing over
  your terminal.
- **⇧⌘' jots a note without opening anything.** Scripts and agents can too:
  `rex do rexnb_note text="deployed to staging"`.
- **Next and Log.** What's still open, and what's done (⌃T), most recent
  first. Every note keeps when it was added, edited and done.
- **Paste anything.** A log, a stack trace, a long command: it goes into one
  note, line breaks and all, and folds to two lines while you're elsewhere.
- **⌃C copies a note, ⌃X deletes it**, and ⌃Z brings back anything you
  didn't mean to do.
- **Your own editor when you want it.** ⌃O opens the note in Vim, VS Code or
  whatever you use, and merges your changes back when it closes.
- **Plain Markdown on disk**, named after the session, on the machine the
  session runs on, so sessions on remote hosts have their notes there too.
- **Light.** A single native program of about 1 MB: no daemon, no
  background work, no CPU while you're not typing.

It isn't a notes app: there are no links, tags, folders or search. It does
one thing: keep the thread of a piece of work with the work.

## Install

Needs Rex 1.0 or later, on macOS or Linux (x86_64 or arm64). On the Mac where
you use the Rex app:

```sh
curl -fsSL https://raw.githubusercontent.com/Jadon-Jesse/rexnb/master/install.sh | sh
```

The installer downloads the latest [release](https://github.com/Jadon-Jesse/rexnb/releases)
for your machine, checks it against the release's `SHA256SUMS`, and adds one
block to `~/.config/rex/init.lua` (backing it up first, and putting it back if
Rex can't load the result). Run it again to update; open notes pick up the new
version by themselves.

**Sessions on other machines.** A session's note lives on the machine the
session runs on, so each host you use needs the program too. On a server
without the Rex app, the same command installs just the program:

```sh
ssh my-server 'curl -fsSL https://raw.githubusercontent.com/Jadon-Jesse/rexnb/master/install.sh | sh'
```

**Uninstall** with `sh ~/.local/lib/rexnb/uninstall.sh`. Your notes stay
where they are.

<details>
<summary><b>Build from source</b></summary>

With a [Rust toolchain](https://rustup.rs) (1.89 or later):

```sh
git clone https://github.com/Jadon-Jesse/rexnb.git && cd rexnb
./install.sh                                         # this machine
./install.sh --host laptop --host build.example.com  # and others, over ssh
```

`--host` takes a label from `rex hosts` or anything `ssh` can reach. A Mac
with the Rex app gets the program and the actions; a Linux server gets a
static binary built on your Mac. `./uninstall.sh [--host HOST]` removes it.

</details>

## Keys

In Rex (also in the command palette, under *Session Notes*):

| Key | |
|---|---|
| ⌘' | View Session Notes: open the note, or hide it when it's open |
| ⇧⌘' | Session Note: add a line to the note from the palette, without opening it |

In the note:

| Key | |
|---|---|
| typing, arrows, ⌥←/→, Home/End, ⌃A/⌃E | edit and move as usual |
| ⏎ / ⌃N | a new note below / at the end of Next |
| ⌃T | done: the note moves to the top of Log (in Log, opens it again) |
| ⇥ | between Next and Log |
| ⌥↑ / ⌥↓ | to the note before / after, past a long one in one key |
| ⌃C | copy the note, all of it |
| ⌃X | delete the note |
| ⌃Z / ⌃Y | undo / redo |
| ⌃K, ⌃U, ⌃W | delete to the end of the line, to its start, the word before |
| ⌃O | open the note in your own editor |
| Esc | hide |

Notes save themselves as you type. A paste can be up to 1 MB, and so can a
copy. Rex shows the ⇧⌘' prompt in every Rex app connected to the server, so
it also appears on your other devices; the first answer wins.

## Settings

In the block the installer added to `~/.config/rex/init.lua`:

```lua
ok, rexnb = pcall(rexnb.setup, {
  editor = "nvim",           -- what ⌃O opens; default: $VISUAL or $EDITOR
  open_in = "editor",        -- open the note straight in that editor
  appearance = "light",      -- "dark" (default) or "light"
  mouse = true,              -- click to place the cursor, scroll with the wheel
  keys = { view = "cmd+'", note = "shift+cmd+'" },  -- false turns one off
})
```

Then `rex config reload`. GUI editors need their wait flag, like `subl -w`
or `code --wait`. Move or resize the note pane and it opens there next time.

## Your notes

Each note is a Markdown file named after its session, in
`~/.local/share/rexnb/notes/` on the machine the session runs on (or
`$REXNB_DIR`). The times sit in comments that Markdown viewers hide, and a
note's further lines are indented under it:

```markdown
# api-work

## Next
- [ ] ask Sam about clock skew <!-- added 2026-12-04 14:05:00 -->
- [ ] CI failed on feat/auth:
      error[E0308]: mismatched types
        --> src/auth/refresh.rs:42:17 <!-- added 2026-12-04 15:10:02 -->

## Log
- [x] repro with -count=50 <!-- added 2026-12-03 09:10:00; done 2026-12-04 14:02:40 -->
```

When a session closes, its note stays where it is; nothing deletes it. The
last 12 versions of each note are kept in `history/`.

## How it keeps your notes safe

- **Atomic writes.** A note is written to a temporary file, synced, and
  renamed into place, so a crash or a full disk can't leave half a note.
- **Nothing is overwritten.** The note pane, ⇧⌘' and your editor all lock the
  note and merge with what's on disk before writing, so a line added from the
  palette while you type is kept.
- **Your editor works on a copy**, in a pane of its own. Its changes are
  merged in when it closes, whatever happened to the note pane meanwhile.
- **Undo is yours alone.** It takes back your own edits, never a note that
  arrived from elsewhere.
- **It only touches its own panes.** Any other pane, whatever it's called, is
  never closed, moved or written to.

## Development

```sh
cargo test
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

`src/` is the note pane (Rust and [ratatui](https://ratatui.rs)) and
`lua/rexnb.lua` the Rex actions. To try the actions against one session with
scratch notes, without touching your config:

```sh
cargo build --release
rex do -s SESSION dev/try.lua --action rexnb_view
```

The demo above is recorded with [VHS](https://github.com/charmbracelet/vhs)
from `docs/demo/demo.tape`: `docs/demo/render.sh` rebuilds it (it needs
Docker).

**Releasing:** set the version in `Cargo.toml`, add its section to
`CHANGELOG.md`, merge to `master`, and push a tag like `v0.2.0`. The release
workflow builds macOS and static Linux archives, writes `SHA256SUMS`, and
publishes the release.

## Disclaimer

rexnb is vibe-coded: it was built largely by talking it through with an AI
coding assistant, rather than written line by line. It's tested, reviewed and
careful with your notes, but read the code before you trust it with anything
that matters, and keep your own backups. It comes with no warranty (see the
license).[^1]

[^1]: It does work, though: it's used every day for real work in Rex by the
    person who made it.

## License

[Apache License 2.0](LICENSE).
