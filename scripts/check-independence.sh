#!/bin/sh
# Proves seyal-core builds and tests alone (copied out of the monorepo with the crates it may
# share: the seyal-protocol contract, the seyal-client client and the seyal-browser engine), has no
# GUI/GPU deps, and never depends on seyal-term. The contract and browser crates depend on no other
# Seyal crate.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
if grep -nE 'seyal-term|\.\./' "$root/crates/seyal-core/Cargo.toml" | grep -vE 'seyal-(protocol|client) = \{ path = "\.\./seyal-(protocol|client)" \}|seyal-browser = \{ path = "\.\./seyal-browser", optional = true \}'; then echo "core depends on a sibling other than seyal-protocol, seyal-client and seyal-browser" >&2; exit 1; fi
if grep -nE 'seyal-(core|term)' "$root/crates/seyal-client/Cargo.toml"; then echo "the client crate depends on core or term" >&2; exit 1; fi
if grep -nE 'seyal-(core|term|client)|path *=' "$root/crates/seyal-protocol/Cargo.toml"; then echo "the contract crate depends on a Seyal crate" >&2; exit 1; fi
if grep -nE 'seyal-(core|term|client|protocol)|path *=' "$root/crates/seyal-browser/Cargo.toml"; then echo "the browser crate depends on a Seyal crate" >&2; exit 1; fi
# The copies below have no rust-toolchain.toml; without this a rustup with no default toolchain
# (a fresh Linux install) cannot choose a cargo there.
[ -n "${RUSTUP_TOOLCHAIN:-}" ] || RUSTUP_TOOLCHAIN=$(sed -n 's/^channel *= *"\(.*\)"/\1/p' "$root/rust-toolchain.toml"); export RUSTUP_TOOLCHAIN
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/seyal-core" "$tmp/seyal-protocol" "$tmp/seyal-client" "$tmp/seyal-browser"
(cd "$root/crates/seyal-core" && tar --exclude target -cf - .) | (cd "$tmp/seyal-core" && tar xf -)
(cd "$root/crates/seyal-protocol" && tar --exclude target -cf - .) | (cd "$tmp/seyal-protocol" && tar xf -)
(cd "$root/crates/seyal-client" && tar --exclude target -cf - .) | (cd "$tmp/seyal-client" && tar xf -)
(cd "$root/crates/seyal-browser" && tar --exclude target -cf - .) | (cd "$tmp/seyal-browser" && tar xf -)
# Crates adopt the root [workspace.lints]; a copy has no workspace, so inline the table.
for crate in seyal-protocol seyal-client seyal-browser seyal-core; do
python3 -I - "$root/Cargo.toml" "$tmp/$crate/Cargo.toml" <<'PY'
import re, sys
root, crate = (open(p).read() for p in sys.argv[1:])
lints = "".join(re.findall(r"^\[workspace\.lints[^\n]*\n(?:(?!\[).*\n?)*", root, re.M)).replace("[workspace.lints", "[lints")
crate = re.sub(r"^\[lints\]\nworkspace = true\n", "", crate, flags=re.M)
open(sys.argv[2], "w").write(crate.rstrip("\n") + "\n\n" + lints)
PY
done
cd "$tmp/seyal-core"
sh scripts/with-zig.sh cargo build --release ${LOCKED:+--locked}
if cargo tree -e normal --prefix none | grep -Ei '^(wgpu|winit|gpui|metal|ash|cosmic-text|fontdb)'; then
  echo "core links graphics crates" >&2; exit 1
fi
[ -n "${SYNC_LOCK:-}" ] && cp Cargo.lock "$root/crates/seyal-core/Cargo.lock"
# The contract crate builds and tests alone, with serde as its only dependency family.
cd "$tmp/seyal-protocol"
[ -f Cargo.lock ] || cargo generate-lockfile ${LOCKED:+--locked}
cargo test --release ${LOCKED:+--locked} --quiet
# Allowlist: the contract crate's direct dependencies are exactly serde and serde_json.
direct=$(cargo tree -p seyal-protocol -e normal --depth 1 --prefix none | sed 1d | awk '{print $1}' | sort -u | tr '\n' ' ')
if [ "$direct" != "serde serde_json " ]; then
  echo "the contract crate's direct dependencies must be exactly serde and serde_json, found: $direct" >&2; exit 1
fi
[ -n "${SYNC_LOCK:-}" ] && cp Cargo.lock "$root/crates/seyal-protocol/Cargo.lock"
# The client crate depends on the contract and nothing else of ours.
cd "$tmp/seyal-client"
[ -f Cargo.lock ] || cargo generate-lockfile ${LOCKED:+--locked}
cargo test --release ${LOCKED:+--locked} --quiet
direct=$(cargo tree -p seyal-client -e normal --depth 1 --prefix none | sed 1d | awk '{print $1}' | sort -u | tr '\n' ' ')
if [ "$direct" != "nix serde serde_json seyal-protocol " ]; then
  echo "the client crate's direct dependencies must be exactly nix, serde, serde_json and seyal-protocol, found: $direct" >&2; exit 1
fi
[ -n "${SYNC_LOCK:-}" ] && cp Cargo.lock "$root/crates/seyal-client/Cargo.lock"
# The browser engine builds and tests alone and depends on no Seyal crate.
cd "$tmp/seyal-browser"
[ -f Cargo.lock ] || cargo generate-lockfile ${LOCKED:+--locked}
cargo test --release ${LOCKED:+--locked} --quiet
direct=$(cargo tree -p seyal-browser -e normal --depth 1 --prefix none | sed 1d | awk '{print $1}' | sort -u | tr '\n' ' ')
if [ "$direct" != "libc rustix serde_json " ]; then
  echo "the browser crate's direct dependencies must be exactly libc, rustix and serde_json, found: $direct" >&2; exit 1
fi
[ -n "${SYNC_LOCK:-}" ] && cp Cargo.lock "$root/crates/seyal-browser/Cargo.lock"
# The service-only client build must not contain seyal-core or its native and process dependencies.
cd "$root"
tree=$(cargo tree ${LOCKED:+--locked} -p seyal-term --no-default-features -e normal --prefix none)
if printf '%s\n' "$tree" | grep -E '^(seyal-core|libghostty-vt|libghostty-vt-sys|portable-pty|regex|toml|sha2) '; then
  echo "service-only seyal-term links seyal-core or the core runtime" >&2; exit 1
fi
ours=$(printf '%s\n' "$tree" | awk '/^seyal-/ {print $1}' | sort -u | tr '\n' ' ')
if [ "$ours" != "seyal-client seyal-protocol seyal-term " ]; then
  echo "service-only seyal-term must link exactly seyal-client and seyal-protocol of ours, found: $ours" >&2; exit 1
fi
# An ungated use of seyal-core in the service-only build fails here, outside the Makefile's clippy.
cargo check ${LOCKED:+--locked} -p seyal-term --no-default-features
# The default (embedded) build still links the runtime.
cargo tree ${LOCKED:+--locked} -p seyal-term -e normal --prefix none | grep -q '^seyal-core ' || { echo "default seyal-term lost the embedded adapter" >&2; exit 1; }
python3 -I scripts/check-boundaries.py --self-test
python3 -I scripts/check-boundaries.py
echo "seyal-core is independent"
