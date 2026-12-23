#!/bin/sh
# bench/race.sh [processor for Koji] [processor for Rust]
# Without them, each is built as it ships: Koji for all, Rust for any x86-64.
set -e
cd "$(dirname "$0")/.."
cargo build --release --quiet
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
target/release/koji build bench/pixels/pixels.koji --lib --cpu "${1:-auto}" -o "$out/libpixels.a" >/dev/null
rustc --edition=2024 -Copt-level=3 -Ctarget-cpu="${2:-x86-64}" bench/pixels/main.rs \
  -Clink-arg="$out/libpixels.a" -Clink-arg=-lm -o "$out/race"
"$out/race"
