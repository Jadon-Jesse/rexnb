# Changelog

All notable changes to rexnb are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and rexnb uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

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

[Unreleased]: https://github.com/Jadon-Jesse/rexnb/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/Jadon-Jesse/rexnb/releases/tag/v0.1.0
