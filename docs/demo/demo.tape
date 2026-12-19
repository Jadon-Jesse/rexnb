# The rexnb demo, rendered with VHS by render.sh (docs/demo/demo.gif).
# A terminal session; ⌘' brings the session's note up as a floating pane over
# it (tmux stands in for Rex here), Esc puts it away.

Output demo.gif

Set Shell "bash"
Set FontSize 15
Set LineHeight 1.25
Set Width 1120
Set Height 800
Set Padding 18
Set Margin 24
Set MarginFill "#07080B"
Set WindowBar Colorful
Set WindowBarSize 34
Set BorderRadius 12
Set TypingSpeed 50ms
Set CursorBlink false
Set Theme { "name": "rexnb", "background": "#0F1115", "foreground": "#E6E8EE", "cursor": "#6EE7B7", "selection": "#2A2E37", "black": "#0F1115", "red": "#F87171", "green": "#6EE7B7", "yellow": "#FCD34D", "blue": "#93C5FD", "magenta": "#C4B5FD", "cyan": "#67E8F9", "white": "#E6E8EE", "brightBlack": "#5B606B", "brightRed": "#FCA5A5", "brightGreen": "#A7F3D0", "brightYellow": "#FDE68A", "brightBlue": "#BFDBFE", "brightMagenta": "#DDD6FE", "brightCyan": "#A5F3FC", "brightWhite": "#FFFFFF" }

# A session called api-work, in ~/src/api on branch feat/auth, with a few
# notes already; its note runs in the background, as in Rex. `cargo test`
# fails the first time and passes after.
Hide
Type "mkdir -p /root/src/api/.git /tmp/data/notes && echo 'ref: refs/heads/feat/auth' > /root/src/api/.git/HEAD && cp note.md /tmp/data/notes/01aaaaaa-0000-7000-8000-0000000000de.md"
Enter
Type "cd /root/src/api && tmux -u -L note -f /vhs/note-tmux.conf new-session -d -s note -x 60 -y 20 '/vhs/rexnb open --session session:01aaaaaa-0000-7000-8000-0000000000de --label api-work --cwd /root/src/api --dir /tmp/data' && tmux -L note load-buffer /vhs/paste.txt"
Enter
Type "tmux -u -f /vhs/tmux.conf"
Enter
Sleep 1s
Type `cargo() { if [ -e /tmp/fixed ]; then cat /vhs/cargo-ok.txt; else touch /tmp/fixed; cat /vhs/cargo-fail.txt; return 101; fi; }; PS1='\[\e[38;2;110;231;183m\]~/src/api\[\e[0m\] \[\e[38;2;91;96;107m\]feat/auth\[\e[0m\] $ '; clear`
Enter
Sleep 500ms
Show
Sleep 800ms

# Working in the terminal: the build breaks.
Type "cargo test"
Enter
Sleep 2.2s

# ⌘': the session's note, floating over the terminal. (The recording waits,
# out of sight, until the stand-in popup has drawn it.)
Hide
Alt+n
Wait+Screen@10s /api-work/
Ctrl+G
Sleep 200ms
Show
Sleep 1.4s

# Write a note, and mark one done (⌃T).
Ctrl+N
Type "ask Sam about clock skew"
Sleep 800ms
Up
Sleep 400ms
Ctrl+T
Sleep 1.2s

# Paste the error into a new note: one note, line breaks and all.
Ctrl+N
Ctrl+B
Type "]"
Sleep 2s

# Start the next note: the long one folds. Back up into it: it opens.
Ctrl+N
Sleep 1.6s
Up
Sleep 1.2s

# ⌃C copies it; ⌃X deletes it; ⌃Z brings it back.
Ctrl+C
Sleep 1.5s
Ctrl+X
Sleep 1.4s
Ctrl+Z
Sleep 1.2s

# Esc: the note goes, the terminal is as it was. Fix it, test again.
Escape
Sleep 1.8s
Type "cargo test"
Enter
Sleep 1.8s

# ⌘' again: the note, just as it was. The error's fixed: done.
Hide
Alt+n
Wait+Screen@10s /api-work/
Ctrl+G
Sleep 200ms
Show
Sleep 1.2s
Ctrl+T
Sleep 2.4s
Escape
Sleep 1.5s
