# VHS (https://github.com/charmbracelet/vhs) with tmux, so the demo can paste
# the way Rex does (one bracketed paste, not typed keys). Built and used by
# render.sh.
FROM ghcr.io/charmbracelet/vhs:latest
RUN apt-get update && apt-get install -y --no-install-recommends tmux \
    && rm -rf /var/lib/apt/lists/*
ENV LANG=C.UTF-8 LC_ALL=C.UTF-8
