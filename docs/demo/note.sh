#!/bin/sh
# The floating pane: the session's note, which runs in the background from
# the start (see demo.tape). Esc detaches it, and the caption says so.
TMUX='' tmux -u -L note attach -t note
tmux display-message -d 1600 "  esc   hide"
