#!/bin/sh
# Renders docs/demo/demo.gif from demo.tape: builds rexnb for Linux, then
# runs VHS in Docker (no tools installed on this machine). Run from the
# repository root:  docs/demo/render.sh
set -eu

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
DEMO="$ROOT/docs/demo"
case "$(uname -m)" in arm64 | aarch64) arch=aarch64 ;; *) arch=x86_64 ;; esac

bin=$("$ROOT/scripts/build-linux.sh" "$arch")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp "$bin" "$work/rexnb"
for f in demo.tape note.md paste.txt cargo-fail.txt cargo-ok.txt tmux.conf note-tmux.conf note.sh; do
  cp "$DEMO/$f" "$work/"
done

docker build -q -t rexnb-vhs "$DEMO" >/dev/null
docker run --rm -v "$work:/vhs" rexnb-vhs demo.tape
cp "$work/demo.gif" "$DEMO/demo.gif"
echo "docs/demo/demo.gif: $(du -h "$DEMO/demo.gif" | cut -f1)"
