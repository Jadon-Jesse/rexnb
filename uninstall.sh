#!/bin/sh
# Removes rexnb: the block in Rex's init.lua, the rexnb program, and its
# installed files. Notes stay where they are.
#
#   ./uninstall.sh                      this machine, from a checkout
#   sh ~/.local/lib/rexnb/uninstall.sh  this machine, after a release install
#   ./uninstall.sh --host HOST          another machine, over ssh (repeatable)
set -eu

ROOT=$(cd "$(dirname "$0")" && pwd)
BIN_DIR="${REXNB_BIN_DIR:-$HOME/.local/bin}"
LIB_DIR="${REXNB_LIB_DIR:-$HOME/.local/lib/rexnb}"

HOSTS=""
while [ $# -gt 0 ]; do
  case $1 in
    --host) HOSTS="$HOSTS $2"; shift 2 ;;
    --host=*) HOSTS="$HOSTS ${1#--host=}"; shift ;;
    -h | --help) sed -n '2,7p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "rexnb: unknown argument $1" >&2; exit 1 ;;
  esac
done

# The step that takes rexnb out of init.lua: beside this script (a release
# install) or in a checkout's scripts folder.
REMOVE="$ROOT/remove-from-init.sh"
[ -f "$REMOVE" ] || REMOVE="$ROOT/scripts/remove-from-init.sh"
[ -f "$REMOVE" ] || { echo "rexnb: can't find remove-from-init.sh beside $0" >&2; exit 1; }

ssh_dest() {
  endpoint=$(rex hosts 2>/dev/null | awk -v h="$1" 'tolower($1) == tolower(h) { print $2; exit }')
  case $endpoint in ssh://*) echo "${endpoint#ssh://}" ;; *) echo "$1" ;; esac
}

# A step that fails stops here (set -e): the program stays while Rex may
# still have actions that run it.
if [ -z "$HOSTS" ]; then
  sh "$REMOVE"
  rm -f "$BIN_DIR/rexnb"
  rm -rf "$LIB_DIR"
  echo "  removed rexnb from this machine; notes are still in ${REXNB_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}/rexnb}"
else
  for host in $HOSTS; do
    dest=$(ssh_dest "$host")
    ssh -o BatchMode=yes "$dest" 'sh -s' <"$REMOVE"
    ssh -o BatchMode=yes "$dest" 'rm -f "$HOME/.local/bin/rexnb"; rm -rf "$HOME/.local/lib/rexnb"'
    echo "  removed rexnb from $host; its notes are still in ~/.local/share/rexnb"
  done
fi
