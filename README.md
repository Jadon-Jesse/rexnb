# ✎ rexnb

[![CI](https://github.com/Jadon-Jesse/rexnb/actions/workflows/ci.yml/badge.svg)](https://github.com/Jadon-Jesse/rexnb/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Jadon-Jesse/rexnb)](https://github.com/Jadon-Jesse/rexnb/releases/latest)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)

Session notes for [Rex](https://www.superlogical.com/rex). One small note per
session, in a floating pane a keystroke away, so that coming back to a
session after an hour or a week starts with *where was I?* already answered.

It isn't a notes app. There are no links, tags, folders, or search. It does
one thing: keep the thread of a piece of work with the work.

```
  ◆ api-work                                        edited 3d ago
  ~/src/api · feat/auth
  ──────────────────────────────────────────────────────────────

  N E X T                                                 2 open
  ○ mock time.Now in refresh_test                   Dec 04 14:02
▎ ○ ask Sam about clock skew                        Dec 04 15:10

  L O G                                                   2 done
  ✓ found the race in refresh()                     Dec 04 16:00
  ✓ repro with -count=50                            Dec 04 14:02
  ──────────────────────────────────────────────────────────────
  added Dec 04 14:05 · edited Dec 04 15:10    ⏎ new  ⌃T done  esc hide
```

## Install

Needs [Rex](https://www.superlogical.com/rex) 1.0 or later. rexnb runs on
macOS and Linux (x86_64 and arm64); Windows isn't supported yet.

On the Mac where you use the Rex app:

```sh
curl -fsSL https://raw.githubusercontent.com/Jadon-Jesse/rexnb/master/install.sh | sh
```

The installer downloads the latest release for your machine from
[Releases](https://github.com/Jadon-Jesse/rexnb/releases), checks it against
the release's `SHA256SUMS`, and installs:

- the `rexnb` program, in `~/.local/bin`;
- the Rex actions and their helpers, in `~/.local/lib/rexnb`;
- one block in `~/.config/rex/init.lua` that loads the actions. It backs
  `init.lua` up first, checks the result with `rex config check`, and
  reloads Rex. If anything fails, your old `init.lua` goes back.

Run it again to update: note panes that are open pick up the new version by
themselves. To install a particular version, add `-s -- --release v0.1.0`
after `sh`.

### Other machines

A session's note pane runs on the machine the session runs on, and its note
is kept there. So every host whose sessions you use from the Rex app needs
the `rexnb` program too. On each host, run the same command; on a server
(one without the Rex app) it installs only the program, a single static
binary with no dependencies:

```sh
ssh my-server 'curl -fsSL https://raw.githubusercontent.com/Jadon-Jesse/rexnb/master/install.sh | sh'
```

The actions run on the Mac you're using and start `rexnb` on the server.

### Uninstall

```sh
sh ~/.local/lib/rexnb/uninstall.sh
```

It takes the block out of `init.lua` (backing it up first), reloads Rex,
and removes the program. Your notes stay where they are. If Rex doesn't
reload, it says so and stops, rather than reporting success.

### Build from source

With a [Rust toolchain](https://rustup.rs) (1.89 or later):

```sh
git clone https://github.com/Jadon-Jesse/rexnb.git
cd rexnb
./install.sh                                  # build, and install on this machine
./install.sh --host laptop --host build.example.com   # and on other machines, over ssh
```

`--host` takes a label from `rex hosts` or anything `ssh` can reach. A Mac
with the Rex app gets the program and the actions; a Linux server gets a
static binary built on your Mac, with nothing else installed there.
`./uninstall.sh` (with `--host HOST` for other machines) removes it again.

## Using it

| Key | Action | |
|---|---|---|
| **⌘'** | View Session Notes | Opens the session's note in the tab you're in. Press it again to hide it. |
| **⇧⌘'** | Session Note | A one-line box in the command palette: what you type becomes a note at the end of this session's Next, with the time. The note pane doesn't open. It reports success only once the note is saved; if it can't be saved, you get the error instead. An open note shows it straight away. |
| | Hide Session Notes | Puts the note away. It keeps running out of sight, and nothing is left over your terminal. |

All three are in the command palette under *Session Notes*. Session Note also
works from a script or an agent: `rex do rexnb_note text="deployed to staging"`.

Rex shows an action's palette prompt in every Rex app connected to the
server, so the Session Note box also opens on your other devices. The first
answer wins, and the others close.

### The note

A session's notes take their name from the session: the name Rex shows for
it, following it when you rename the session. When another session has the
same name, the short ID that `rex ls` shows is added (`api-work · 5baf6a`),
the way Rex tells them apart.

There are two parts, always in the same places:

- **Next**: your notes, one per line, in the order you wrote them.
- **Log**: notes you've marked done, the most recently done on top.

Every note keeps its times: when it was added, when it was last edited, and
when it was done. The column on the right shows the latest of them; the
status line at the bottom shows them all for the note you're on.

The headings aren't text you can delete, and the structure can't be broken
by typing. On disk the note is plain markdown in exactly that shape, with
the times in a comment that markdown viewers hide:

```markdown
# api-work

## Next
- [ ] ask Sam about clock skew <!-- added 2026-12-04 14:05:00; edited 2026-12-04 15:10:02 -->

## Log
- [x] repro with -count=50 <!-- added 2026-12-03 09:10:00; done 2026-12-04 14:02:40 -->
```

Notes written by earlier versions of rexnb (with a title, Now, Next and Log)
are read without losing a line: Now's lines become notes, and old log
entries go to Log. The old version is kept in `history/`.

### Keys in the note

| Key | |
|---|---|
| typing, arrows, ⌥←/→, Home/End, ⌃A/⌃E | edit and move as usual (Home/End and ⌃A/⌃E go to the start and end of the line) |
| ⌥↑ / ⌥↓ | to the note before / after, past a long one in one key |
| ⏎ | a new note below (taking the text after the cursor with it) |
| ⌃T | mark the note done: it moves to the top of Log. In Log, open it again |
| ⇥ | between Next and Log |
| ⌃N | a new note at the end of Next |
| ⌃K, ⌃U, ⌃W | delete to the end of the line, to its start, the word before |
| ⌃C | copy the note you're on, all of it, to your clipboard |
| ⌃X | delete the note you're on (⌃Z brings it back) |
| ⌃Z / ⌃Y | undo / redo |
| ⌃O | edit the note in your own editor, in a pane of its own over the note; it comes back when the editor closes, merged with anything added meanwhile |
| ⌃S | save now (it saves by itself, quietly, as you type) |
| esc | hide |

### Pasting and long notes

A paste goes into the note you're on, line breaks and all: however many
lines it has, it's one note. A note longer than three rows folds to its
first two and a `… 41 more lines` row while you're on another note, so long
pastes don't flood the list; move onto it (or click it) and it opens out.
⌥↑ and ⌥↓ skip past it. A paste can be up to 1 MB, and ⌃C copies a note
of up to 1 MB. In the file, a note's further lines are indented under it,
the way Markdown continues a list item:

```markdown
- [ ] build failed on CI:
      error[E0308]: mismatched types
        --> src/app.rs:12:5 <!-- added 2026-12-16 14:02:11 -->
```

### Where the note opens

In a wide window the note opens in the top-right corner, about 64 columns
by 24 rows, kept to 28–40% of the window's width and 35–55% of its height;
in a narrow window (under 110 columns), nearly the full width but half the
height. Move or resize it and that's where it opens next time.

## Settings

In the block `install.sh` added to `init.lua`:

```lua
ok, rexnb = pcall(rexnb.setup, {
  editor = "nvim",            -- what ⌃O opens; default: your $VISUAL or $EDITOR
  open_in = "editor",         -- open the note straight in that editor
  appearance = "light",       -- "dark" (default) or "light"
  mouse = true,               -- click to place the cursor, wheel to scroll
  keys = { view = "cmd+'", note = "shift+cmd+'" },   -- false turns one off
})
```

Then `rex config reload`. GUI editors need their wait flag, such as
`subl -w` or `code --wait`. Without `editor`, ⌃O opens your shell's
`$VISUAL` or `$EDITOR`, found the way your terminals find it. With
`open_in = "editor"`, opening the note opens your editor at once, and rexnb
shows the note when it closes.

## Where notes live

On the machine each session runs on:

```
~/.local/share/rexnb/            ($REXNB_DIR, or $XDG_DATA_HOME/rexnb)
  notes/<session>.md             the note
  notes/<session>.json           the session's label, folder and branch
  history/<session>/             the last 12 versions, kept before each edit
  panes/<session>/               where the session's note pane runs (empty)
  state.json                     where you last put the note pane (on your Mac)
```

Files and folders are private to your account.

rexnb only ever shows and edits the note of the session you're in. When a
session closes, its note stays where it is, a plain markdown file, and
nothing deletes it: open it in any editor, or delete it yourself when you're
done with it.

## How it stays out of the way and keeps your notes

- **Nothing runs in the background.** No watcher or daemon. The note pane is
  a 900 KB native program that uses about 3 MB of memory and no CPU while
  you aren't typing.
- **Every write is atomic.** Notes are written to a temporary file, synced,
  and renamed into place, so a crash or a full disk can't leave half a note.
- **Saves happen by themselves, quietly**: 300 ms after you stop typing, when
  the pane loses focus or hides, and when the pane closes. Nothing flickers
  to say so; only a failure shows, and stays until the note is safe. Esc
  won't put an unsaved note out of sight: it says why, and a second Esc
  hides it anyway (it keeps trying to save).
- **Writers can't clobber each other.** The note pane, Session Note and
  your editor's changes all lock the note, read it, and merge before writing, so a
  note added from the palette while you're typing is kept. Waiting for the
  lock is short and has a limit: a writer that can't get it reports an error
  rather than hanging, and never writes late.
- **Your own editor gets a copy, in a pane of its own.** ⌃O opens your
  editor in a floating pane over the note, on a working copy; its changes
  are merged into the note when it closes, so nothing added in the meantime
  is lost, and they get their added, edited and done times too. The note
  pane's own terminal is never handed over, so nothing meant for rexnb can
  reach your editor.
- **The edit lasts exactly as long as your editor.** The editor's pane
  runs it under a small rexnb process that holds the edit's lock while the
  editor runs, and merges the copy back itself when the editor ends. The
  note pane only watches that lock, so hiding, moving, closing or reopening
  the note while the editor is open changes nothing, and neither does Rex
  being slow to answer. Close the editor's pane and what it saved is kept.
  If its process is killed outright, the lock frees itself and the next
  look (the note pane, or the note opening) merges what was saved.
- **Undo is yours alone.** Undo and redo take back your own edits only: a
  note that arrived meanwhile (a Session Note, your editor) stays.
- **Nothing covers your work.** Hiding takes the note pane out of the window
  rather than minimizing it, so no capsule sits over your terminal, and focus
  goes back to the pane you were in. The note keeps running, with its undo
  history, ready for the next ⌘'.
- **It only ever touches its own panes.** A pane is a session's note pane
  when rexnb is running in it from that session's folder (`panes/<session>`),
  which Rex reports for every pane. A label like `✎ …` doesn't make a pane
  rexnb's: any other pane, whatever it's called, is never closed, moved,
  hidden or written to.
- **A note pane edits the note it shows.** Its header names the note's
  session, so a note pane in a tab you moved to another session is still,
  visibly, that session's note. View Session Notes in the new session
  opens that session's own note. Two sessions with the same long name keep
  their short IDs in the header and pane label, however much of the name
  is cut.
- **It repairs itself.** After a server restart a note pane comes back as a
  plain shell; rexnb recognises it by the block it recorded for the note
  (Rex keeps block IDs across restarts), and the next ⌘' replaces it with
  the note. A pane in another tab moves to the one you're in.
- **It updates itself.** When `install.sh` replaces the program, open note
  panes notice, save, and restart as the new version in place.
- **Times are yours.** A note on a server in another time zone still logs in
  the time of the Mac you're using.
- **History.** Before the first save of each editing run, the old version is
  copied to `history/`.

## Development

```sh
cargo test             # the note format, editing, merging, layout
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo build --release
```

`lua/rexnb.lua` holds the Rex actions; `src/` holds the program.
`scripts/build-linux.sh` cross-builds static Linux binaries (x86_64 and
aarch64) with Rust's own linker. To try changes to the Lua side against one
session without touching your config:

```sh
rex do -s SESSION dev/try.lua --action rexnb_view                  # this Mac, scratch notes
rex -S HOST do -s SESSION dev/try-remote.lua --action rexnb_view   # a session on another host
```

The second runs the Lua here with its Rex calls going to `HOST`, which is
what the Rex app does for a session on another host.

## Releasing

Update the version in `Cargo.toml` and add its section to `CHANGELOG.md`,
merge to `master`, then push a tag:

```sh
git tag v0.1.1 && git push origin v0.1.1
```

The release workflow builds macOS (Apple silicon, Intel) and static Linux
(x86_64, arm64) archives, writes `SHA256SUMS`, and publishes the release
with the changelog's notes. The installer always fetches the latest release.

## License

Apache License 2.0. See [LICENSE](LICENSE).
