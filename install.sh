#!/bin/sh
# Installs rexnb: session notes for the Rex terminal.
#
#   curl -fsSL https://raw.githubusercontent.com/Jadon-Jesse/rexnb/master/install.sh | sh
#                                the latest release, downloaded and checked
#                                against its SHA256SUMS: no Rust needed
#   ./install.sh                 from a checkout: builds from source (needs Rust)
#
# Options:
#   --release [VERSION]          install a release (default: the latest), even
#                                from a checkout. VERSION is a tag, like v0.1.0
#   --program-only               just the program, not the Rex actions: for a
#                                server whose sessions you use from another Mac
#   --actions                    also add the actions where there's no Rex app
#   --host HOST                  from a checkout: install on another machine
#                                over ssh (repeatable)
#
# A session's note pane runs on the machine the session runs on, so every
# machine whose sessions you use needs the program. A Mac with the Rex app
# also gets the actions (the keys), added to Rex's init.lua, which is backed
# up first and put back if Rex can't load it. Safe to run again.
set -eu

REPO="Jadon-Jesse/rexnb"
RELEASES="${REXNB_RELEASE_URL:-https://github.com/$REPO/releases}"
BIN_DIR="${REXNB_BIN_DIR:-$HOME/.local/bin}"
LIB_DIR="${REXNB_LIB_DIR:-$HOME/.local/lib/rexnb}"

say() { printf '  %s\n' "$*"; }
die() { printf 'rexnb: %s\n' "$*" >&2; exit 1; }

usage() {
  if [ -f "$0" ]; then sed -n '2,22p' "$0" | sed 's/^# \{0,1\}//'; else echo "see https://github.com/$REPO#install"; fi
  exit "${1:-0}"
}

HOSTS=""
MODE=""
VERSION="latest"
ACTIONS=auto
while [ $# -gt 0 ]; do
  case $1 in
    --release)
      MODE=release
      case ${2:-} in v[0-9]* | [0-9]*) VERSION=$2; shift ;; esac
      shift ;;
    --release=*) MODE=release; VERSION=${1#--release=}; shift ;;
    --program-only) ACTIONS=no; shift ;;
    --actions) ACTIONS=yes; shift ;;
    --host) [ $# -ge 2 ] || usage 1; HOSTS="$HOSTS $2"; shift 2 ;;
    --host=*) HOSTS="$HOSTS ${1#--host=}"; shift ;;
    -h | --help) usage 0 ;;
    *) printf 'rexnb: unknown argument %s\n\n' "$1" >&2; usage 1 ;;
  esac
done
case $VERSION in latest | v*) ;; *) VERSION="v$VERSION" ;; esac

# Run from a checkout (this file, beside Cargo.toml): build from source,
# unless a release was asked for. Piped from curl: install a release.
ROOT=""
if [ -f "$0" ] && [ -f "$(dirname "$0")/Cargo.toml" ] && [ -f "$(dirname "$0")/src/main.rs" ]; then
  ROOT=$(cd "$(dirname "$0")" && pwd)
fi
[ -n "$MODE" ] || { if [ -n "$ROOT" ]; then MODE=source; else MODE=release; fi; }
[ -z "$HOSTS" ] || [ "$MODE" = source ] ||
  die "--host installs from a checkout. With a release, run the installer on that machine instead"

# Whether this machine has the Rex app: its actions belong in this machine's
# init.lua. A server without the app only needs the program.
has_app() {
  [ "$(uname -s)" = Darwin ] && [ -d "$HOME/Library/Application Support/com.superlogical.rex" ]
}

wants_actions() {
  case $ACTIONS in yes) return 0 ;; no) return 1 ;; esac
  has_app
}

# Puts a file in place by copy and rename, so a running note pane keeps its
# program intact.
put() { # SRC DEST MODE
  mkdir -p "$(dirname "$2")"
  cp "$1" "$2.new.$$"
  chmod "$3" "$2.new.$$"
  mv -f "$2.new.$$" "$2"
}

path_hint() {
  case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) say "note: $BIN_DIR isn't on your PATH. rexnb doesn't need it to be, but to run it yourself add:"
       say "  export PATH=\"$BIN_DIR:\$PATH\"" ;;
  esac
}

keys_hint() {
  printf '\n  ⌘'"'"'    View Session Notes (again to hide)\n  ⇧⌘'"'"'   Session Note\n\n'
}

# ------------------------------------------------------------------ release

target_triple() {
  case "$(uname -s)/$(uname -m)" in
    Darwin/arm64 | Darwin/aarch64) echo aarch64-apple-darwin ;;
    Darwin/x86_64) echo x86_64-apple-darwin ;;
    Linux/x86_64 | Linux/amd64) echo x86_64-unknown-linux-musl ;;
    Linux/aarch64 | Linux/arm64) echo aarch64-unknown-linux-musl ;;
    *) die "there's no rexnb build for $(uname -s) $(uname -m) yet (macOS and Linux, x86_64 and arm64). See https://github.com/$REPO#build-from-source" ;;
  esac
}

fetch() { # URL FILE
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL --retry 3 -o "$2" "$1"
  elif command -v wget >/dev/null 2>&1; then
    wget -q -O "$2" "$1"
  else
    die "needs curl or wget to download rexnb"
  fi
}

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | cut -d' ' -f1
  else
    die "needs sha256sum or shasum to check the download"
  fi
}

install_release() {
  triple=$(target_triple)
  asset="rexnb-$triple.tar.gz"
  if [ "$VERSION" = latest ]; then base="$RELEASES/latest/download"; else base="$RELEASES/download/$VERSION"; fi
  printf '✎ Installing rexnb (%s release, %s)\n' "$VERSION" "$triple"

  tmp=$(mktemp -d 2>/dev/null || mktemp -d -t rexnb)
  trap 'rm -rf "$tmp"' EXIT INT TERM
  fetch "$base/$asset" "$tmp/$asset" || die "couldn't download $base/$asset"
  fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS" || die "couldn't download $base/SHA256SUMS"
  want=$(awk -v a="$asset" '$2 == a || $2 == "*" a { print $1; exit }' "$tmp/SHA256SUMS")
  [ -n "$want" ] || die "SHA256SUMS has no entry for $asset"
  [ "$(sha256_of "$tmp/$asset")" = "$want" ] || die "$asset doesn't match its SHA256SUMS entry: not installing it"
  say "downloaded and checked $asset"

  tar -xzf "$tmp/$asset" -C "$tmp"
  pkg="$tmp/rexnb-$triple"
  [ -x "$pkg/rexnb" ] || die "the archive has no rexnb program"
  "$pkg/rexnb" version >/dev/null 2>&1 || die "the downloaded program doesn't run on this machine"

  put "$pkg/rexnb" "$BIN_DIR/rexnb" 755
  say "program: $BIN_DIR/rexnb ($("$BIN_DIR/rexnb" version))"
  for f in rexnb.lua add-to-init.sh remove-from-init.sh uninstall.sh; do
    put "$pkg/$f" "$LIB_DIR/$f" 644
  done
  case "$LIB_DIR" in *'"'* | *'\'*) die "the install folder can't contain quotes or backslashes: $LIB_DIR" ;; esac

  if wants_actions; then
    sh "$LIB_DIR/add-to-init.sh" "$LIB_DIR/rexnb.lua"
    keys_hint
  else
    say "the program only: the Rex actions run on the Mac whose Rex app you use"
  fi
  path_hint
  say "uninstall: sh $LIB_DIR/uninstall.sh"
}

# ------------------------------------------------------------------- source

# The rexnb program for an OS and architecture, built here if needed.
binary_for() {
  case "$1/$2" in
    Darwin/arm64 | Darwin/aarch64)
      [ "$(uname -sm)" = "Darwin arm64" ] || die "build on an Apple silicon Mac to install on one"
      (cd "$ROOT" && cargo build --release --quiet --locked) >&2 || die "the build failed"
      echo "$ROOT/target/release/rexnb" ;;
    Darwin/x86_64)
      if [ "$(uname -sm)" = "Darwin x86_64" ]; then
        (cd "$ROOT" && cargo build --release --quiet --locked) >&2 || die "the build failed"
        echo "$ROOT/target/release/rexnb"
      else
        rustup target add x86_64-apple-darwin >/dev/null 2>&1 || true
        (cd "$ROOT" && cargo build --release --quiet --locked --target x86_64-apple-darwin) >&2 ||
          die "the Intel Mac build failed"
        echo "$ROOT/target/x86_64-apple-darwin/release/rexnb"
      fi ;;
    Linux/x86_64 | Linux/aarch64 | Linux/arm64)
      "$ROOT/scripts/build-linux.sh" "$2" || die "the Linux build failed" ;;
    *) die "rexnb doesn't have a build for $1 $2" ;;
  esac
}

# Where ssh reaches a host: a `rex hosts` label with an ssh:// address, or
# the name as given.
ssh_dest() {
  endpoint=$(rex hosts 2>/dev/null | awk -v h="$1" 'tolower($1) == tolower(h) { print $2; exit }')
  case $endpoint in
    ssh://*) echo "${endpoint#ssh://}" ;;
    *) echo "$1" ;;
  esac
}

install_source() {
  command -v cargo >/dev/null || die "cargo isn't installed: see https://rustup.rs, or install a release (see the README)"
  case "$ROOT" in *'"'* | *'\'*) die "rexnb's folder can't contain quotes or backslashes: $ROOT" ;; esac
  printf '✎ Installing rexnb on this machine, from source\n'
  bin=$(binary_for "$(uname -s)" "$(uname -m)")
  put "$bin" "$BIN_DIR/rexnb" 755
  say "program: $BIN_DIR/rexnb"
  if wants_actions; then
    sh "$ROOT/scripts/add-to-init.sh" "$ROOT/lua/rexnb.lua"
    keys_hint
  else
    say "the program only: the Rex actions run on the Mac whose Rex app you use"
  fi
  path_hint
}

install_host() {
  command -v cargo >/dev/null || die "cargo isn't installed: see https://rustup.rs"
  dest=$(ssh_dest "$1")
  printf '✎ Installing rexnb on %s\n' "$1"
  info=$(ssh -o BatchMode=yes -o ConnectTimeout=10 "$dest" \
    'uname -sm; if [ -d "$HOME/Library/Application Support/com.superlogical.rex" ]; then echo app; else echo server; fi') ||
    die "can't reach $1 over ssh ($dest)"
  os=$(echo "$info" | sed -n 1p | cut -d' ' -f1)
  arch=$(echo "$info" | sed -n 1p | cut -d' ' -f2)
  kind=$(echo "$info" | sed -n 2p)
  if [ "$kind" = app ]; then say "$os $arch, with the Rex app"; else say "$os $arch server"; fi

  bin=$(binary_for "$os" "$arch")
  ssh -o BatchMode=yes "$dest" \
    'set -e; mkdir -p "$HOME/.local/bin"; cat >"$HOME/.local/bin/.rexnb.new"; chmod 755 "$HOME/.local/bin/.rexnb.new"
     mv -f "$HOME/.local/bin/.rexnb.new" "$HOME/.local/bin/rexnb"; "$HOME/.local/bin/rexnb" version >/dev/null' <"$bin" ||
    die "couldn't install the program on $1"
  say "program: ~/.local/bin/rexnb"

  if [ "$kind" = app ] && [ "$ACTIONS" != no ] || [ "$ACTIONS" = yes ]; then
    ssh -o BatchMode=yes "$dest" \
      'set -e; mkdir -p "$HOME/.local/lib/rexnb"; cat >"$HOME/.local/lib/rexnb/.rexnb.lua.new"
       mv -f "$HOME/.local/lib/rexnb/.rexnb.lua.new" "$HOME/.local/lib/rexnb/rexnb.lua"' <"$ROOT/lua/rexnb.lua" ||
      die "couldn't copy the actions to $1"
    ssh -o BatchMode=yes "$dest" 'sh -s -- "$HOME/.local/lib/rexnb/rexnb.lua"' <"$ROOT/scripts/add-to-init.sh" ||
      die "couldn't add rexnb to Rex's init.lua on $1"
  fi
}

if [ "$MODE" = release ]; then
  install_release
elif [ -z "$HOSTS" ]; then
  install_source
else
  for host in $HOSTS; do install_host "$host"; done
fi
