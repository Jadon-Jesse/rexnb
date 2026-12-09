#!/bin/sh
# Takes rexnb's block out of this machine's Rex init.lua (backing it up
# first), reloads Rex, and checks the actions are gone. Fails, saying what to
# do, if Rex doesn't reload. Runs on the machine it edits:
#   ssh HOST sh -s < remove-from-init.sh
set -eu

CONFIG="${REX_CONFIG:-${XDG_CONFIG_HOME:-$HOME/.config}/rex/init.lua}"
BEGIN="-- rexnb: session notes"
END="-- rexnb end"

REX=$(command -v rex 2>/dev/null || true)
[ -n "$REX" ] || REX="$HOME/Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS/rex"

# Whether Rex still has the Session Notes actions. Only a listing Rex
# actually gave counts: if it can't list them, that's an error, never "gone".
has_actions() {
  if ! listed=$("$REX" actions 2>/dev/null); then
    printf "rexnb: couldn't ask Rex which actions it has, so can't confirm rexnb is unloaded.\n" >&2
    printf '       Check that Rex is running (rex actions), then run uninstall again.\n' >&2
    exit 1
  fi
  printf '%s\n' "$listed" | grep -q 'rexnb_view'
}

# Succeeds only once Rex no longer has the actions: a retry after a failed
# reload (the block already gone from init.lua) still checks, and reloads.
unloaded() {
  if ! "$REX" config reload >/dev/null 2>&1; then
    printf 'rexnb: Rex did not reload, so the Session Notes actions are still loaded.\n' >&2
    printf '       Run `rex config reload` on %s to finish removing them.\n' "$(hostname -s 2>/dev/null || hostname)" >&2
    exit 1
  fi
  if has_actions; then
    printf 'rexnb: Rex reloaded, but still has the Session Notes actions (see: rex config check).\n' >&2
    exit 1
  fi
}

if ! { [ -f "$CONFIG" ] && grep -qF -e "$BEGIN" "$CONFIG"; }; then
  # No block, and no Rex here to have loaded one (a server with just the
  # program): nothing to unload.
  [ -x "$REX" ] || exit 0
  # The block is gone already. Done only if Rex has let the actions go too.
  if has_actions; then
    unloaded
  fi
  exit 0
fi

BACKUP="$CONFIG.bak-rexnb-$(date +%Y%m%d-%H%M%S)"
cp "$CONFIG" "$BACKUP"
# Drop the block, and the blank line the installer put before it.
awk -v b="$BEGIN" -v e="$END" '
  index($0, b) == 1 { skip = 1; if (held) held = 0; next }
  skip { if ($0 == e) skip = 0; next }
  { if (held) print ""; held = 0 }
  $0 == "" { held = 1; next }
  { print }
  END { if (held) print "" }
' "$BACKUP" >"$CONFIG"
printf '  removed rexnb from %s (backup: %s)\n' "$CONFIG" "$BACKUP"

# Rex keeps the actions until it reloads: say so if it didn't.
unloaded
