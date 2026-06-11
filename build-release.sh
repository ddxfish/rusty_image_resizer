#!/usr/bin/env bash
# Release builds for Linux + Windows with no $HOME paths embedded in the
# binaries (panic-location strings would otherwise leak the build machine's
# username). Verifies with a string scan at the end — both counts must be 0.
set -e
export RUSTFLAGS="--remap-path-prefix=$HOME=/build"

cargo build --release
cargo build --release --target x86_64-pc-windows-gnu

echo
echo "Binaries:"
ls -lh target/release/rusty_image_resizer target/x86_64-pc-windows-gnu/release/rusty_image_resizer.exe
echo
echo "Leak check (must both be 0):"
strings -a target/release/rusty_image_resizer | grep -c "$USER" || true
strings -a target/x86_64-pc-windows-gnu/release/rusty_image_resizer.exe | grep -c "$USER" || true
