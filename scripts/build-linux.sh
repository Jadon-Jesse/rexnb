#!/bin/sh
# Builds static Linux binaries of rexnb, for servers without a Rust
# toolchain, from this Mac: no Docker or C toolchain needed. rexnb's
# dependencies are all Rust, so Rust's own linker (rust-lld) and its bundled
# musl runtime are enough, and the result runs on any Linux of that
# architecture.
#
#   scripts/build-linux.sh [x86_64|aarch64]...   (default: both)
#
# Prints the path of each binary it built:
#   target/x86_64-unknown-linux-musl/release/rexnb
#   target/aarch64-unknown-linux-musl/release/rexnb
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
[ $# -gt 0 ] || set -- x86_64 aarch64

for arch in "$@"; do
  case ${arch} in
    x86_64 | aarch64) triple="${arch}-unknown-linux-musl" ;;
    arm64) triple="aarch64-unknown-linux-musl" ;;
    *) echo "build-linux: unknown architecture ${arch}" >&2; exit 1 ;;
  esac
  rustup target list --installed 2>/dev/null | grep -qx "${triple}" ||
    rustup target add "${triple}" >&2
  (cd "$ROOT" && RUSTFLAGS="-C linker=rust-lld -C linker-flavor=ld.lld -C link-self-contained=yes" \
    cargo build --release --quiet --locked --target "${triple}") >&2
  echo "$ROOT/target/${triple}/release/rexnb"
done
