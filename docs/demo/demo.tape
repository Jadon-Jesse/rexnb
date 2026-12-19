# The rexnb demo, rendered with VHS by render.sh (docs/demo/demo.gif).
# It runs the note pane on its own, as Rex shows it in a floating pane.

Output demo.gif

Set Shell "bash"
Set FontSize 17
Set LineHeight 1.3
Set Width 780
Set Height 700
Set Padding 20
Set Margin 24
Set MarginFill "#07080B"
Set WindowBar Colorful
Set WindowBarSize 34
Set BorderRadius 12
Set TypingSpeed 55ms
Set CursorBlink false
Set Theme { "name": "rexnb", "background": "#0F1115", "foreground": "#E6E8EE", "cursor": "#6EE7B7", "selection": "#2A2E37", "black": "#0F1115", "red": "#F87171", "green": "#6EE7B7", "yellow": "#FCD34D", "blue": "#93C5FD", "magenta": "#C4B5FD", "cyan": "#67E8F9", "white": "#E6E8EE", "brightBlack": "#5B606B", "brightRed": "#FCA5A5", "brightGreen": "#A7F3D0", "brightYellow": "#FDE68A", "brightBlue": "#BFDBFE", "brightMagenta": "#DDD6FE", "brightCyan": "#A5F3FC", "brightWhite": "#FFFFFF" }

# A session called api-work, in ~/src/api on branch feat/auth, with a few
# notes already. tmux holds a compiler error to paste.
Hide
Type "mkdir -p /root/src/api/.git /tmp/data/notes && echo 'ref: refs/heads/feat/auth' > /root/src/api/.git/HEAD"
Enter
Type "cp note.md /tmp/data/notes/01aaaaaa-0000-7000-8000-0000000000de.md"
Enter
Type "cd /root/src/api && clear && tmux -u -f /vhs/tmux.conf new 'tmux load-buffer /vhs/paste.txt; /vhs/rexnb open --session session:01aaaaaa-0000-7000-8000-0000000000de --label api-work --cwd /root/src/api --dir /tmp/data'"
Enter
Sleep 1.5s
Show
Sleep 1.5s

# Write a note: it gets its time.
Ctrl+N
Type "ask Sam about clock skew"
Sleep 1s

# ⌃T: done, into the log.
Up
Sleep 500ms
Ctrl+T
Sleep 1.5s

# Paste a long error into a new note: one note, line breaks and all.
Ctrl+N
Ctrl+B
Type "]"
Sleep 2s

# Carry on with a new note: the long one folds. Back up into it: it opens.
Ctrl+N
Sleep 2s
Up
Sleep 1.5s

# ⌃C copies the whole note.
Ctrl+C
Sleep 1.8s

# ⌃X deletes it; ⌃Z brings it back.
Ctrl+X
Sleep 1.8s
Ctrl+Z
Sleep 1.5s

# And back to the list.
Down
Sleep 3s
