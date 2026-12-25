#!/bin/sh
# Builds everything in release mode. Needs the pinned Zig and the terminal engine: run it through
# scripts/with-zig.sh, which prepares both.
set -eu
cd "$(dirname "$0")/.."
exec cargo build --release --locked
