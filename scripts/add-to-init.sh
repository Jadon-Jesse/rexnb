#!/bin/sh
# Adds the block that loads rexnb to this machine's Rex init.lua, then checks
# and reloads Rex. Runs on the machine it edits, so install.sh also runs it
# on other hosts over ssh:  ssh HOST sh -s -- LUA_FILE < add-to-init.sh
#
# Backs init.lua up first, and puts it back if Rex can't load the result.
# Doing nothing when the block is already there makes it safe to run again.
set -eu

LUA=${1:?usage: add-to-init.sh /path/to/rexnb.lua}
CONFIG="${REX_CONFIG:-${XDG_CONFIG_HOME:-$HOME/.config}/rex/init.lua}"
BEGIN="-- rexnb: session notes"
END="-- rexnb end"

say() { printf '  %s\n' "$*"; }
die() { printf 'rexnb: %s\n' "$*" >&2; exit 1; }

# The rex command: on the PATH, or inside the Mac app.
REX=$(command -v rex 2>/dev/null || true)
if [ -z "$REX" ]; then
  for candidate in \
    "$HOME/Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS/rex" \
    /Applications/Rex.app/Contents/MacOS/rex; do
    [ -x "$candidate" ] && REX=$candidate && break
  done
fi
[ -n "$REX" ] || die "can't find the rex command on $(hostname)"
case "$LUA" in *'"'* | *'\'*) die "the path can't contain quotes or backslashes: $LUA" ;; esac
[ -f "$LUA" ] || die "no rexnb.lua at $LUA"

mkdir -p "$(dirname "$CONFIG")"
touch "$CONFIG"
BACKUP=""
if grep -qF -e "$BEGIN" "$CONFIG"; then
  say "init.lua already loads rexnb"
else
  BACKUP="$CONFIG.bak-rexnb-$(date +%Y%m%d-%H%M%S)"
  cp "$CONFIG" "$BACKUP"
  cat >>"$CONFIG" <<EOF

$BEGIN. Delete this block to unload it.
do
  local ok, rexnb = pcall(dofile, "$LUA")
  if ok then
    ok, rexnb = pcall(rexnb.setup, {
      -- editor = "nvim",        -- what ⌃O opens; default: your \$VISUAL or \$EDITOR
      -- open_in = "editor",     -- open notes straight in that editor
      -- appearance = "light",   -- or "dark" (the default)
      -- keys = { view = "cmd+'", note = "shift+cmd+'" },
    })
  end
  if not ok then rex.log("warn", "rexnb: " .. tostring(rexnb)) end
end
$END
EOF
  say "init.lua: added the rexnb block (backup: $BACKUP)"
fi

restore() {
  if [ -n "$BACKUP" ]; then
    cp "$BACKUP" "$CONFIG"
    "$REX" config reload >/dev/null 2>&1 || true
    say "put the previous init.lua back"
  fi
  die "$1"
}

"$REX" config check "$CONFIG" >/dev/null 2>&1 || restore "Rex can't load init.lua with rexnb in it (run: rex config check)"
"$REX" config reload >/dev/null 2>&1 || restore "rex config reload failed"
"$REX" actions 2>/dev/null | grep -q 'rexnb_view' || restore "Rex loaded init.lua but rexnb's actions are missing (see: rex server logs)"
say "Rex on $(hostname -s 2>/dev/null || hostname) has the Session Notes actions"
