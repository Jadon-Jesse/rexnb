# Changelog

All notable changes to rexnb are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and rexnb uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Documentation

- The demo shows the note as it's used: a floating pane over a terminal
  session, brought up with ⌘' and put away with Esc.

## [0.2.0] - 2026-12-16

### Added

- **⌃C copies** the note you're on, all of it, to the clipboard of the
  device you're using (through Rex, so it works for sessions on other
  hosts too).
- **⌃X deletes** the note you're on; ⌃Z brings it back.
- **Pasting long content:** a paste goes into the note you're on, line
  breaks and all, as one note (up to 1 MB; line breaks at its end are
  dropped). Notes longer than three rows
  fold to two rows and "… N more lines" while you're elsewhere, and open
  out when you move onto them. **⌥↑ / ⌥↓** jump to the note before or
  after.

### Changed

- **A smaller note pane:** it opens at about 64 columns by 24 rows in the
  top-right corner (narrow windows: nearly full width, half height). Sizes
  remembered from 0.1.0 are reset once; sizes you set after that stay.
- **Esc is the only key that hides the note:** ⌃C now copies, and ⌃Q is
  gone.
- Home/End, ⌃A/⌃E, ⌃K and ⌃U work on the line the cursor is on.
- Undo keeps at most 16 MB of history, so large pastes can't make it grow
  without bound.

### Documentation

- A shorter README with an animated demo, recorded with VHS from
  `docs/demo/demo.tape` (`docs/demo/render.sh` rebuilds it).

### Upgrading

Notes now keep their line breaks: a note's further lines are indented under
it in the file. rexnb 0.1.0 would read each of those lines as a note of its
own, so update every machine whose sessions you use (open note panes pick
up the new version by themselves).

## [0.1.0] - 2026-12-09

The first release: one note per Rex session, a keystroke away.

### Added

- **View Session Notes** (⌘'): opens the session's note in a floating pane
  in the tab you're in; the key again hides it, leaving nothing over your
  terminal.
- **Session Note** (⇧⌘'): adds a line to the session's note from the
  command palette, with the time, without opening it. Works from scripts
  and agents too: `rex do rexnb_note text="…"`.
- **Hide Session Notes**.
- A note with a fixed shape: **Next** for what's open and **Log** for what's
  done, every entry with its added, edited and done times. Named after the
  session, with Rex's short ID when two sessions share a name.
- A structured editor in the terminal (Rust and ratatui), with undo that
  takes back only your own edits.
- ⌃O opens your own editor on a working copy, in a pane of its own; its
  changes are merged back when it closes.
- Atomic, merging saves under a time-limited lock, so nothing added from
  the palette, your editor or the pane is lost, and history snapshots
  before each editing run.
- Sessions on other hosts: each note lives on the machine its session runs
  on; servers need only the static `rexnb` binary.
- An installer that downloads a checked release (macOS and Linux, x86_64
  and arm64), or builds from source, and an uninstaller that leaves notes
  alone.

[Unreleased]: https://github.com/Jadon-Jesse/rexnb/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/Jadon-Jesse/rexnb/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/Jadon-Jesse/rexnb/releases/tag/v0.1.0
