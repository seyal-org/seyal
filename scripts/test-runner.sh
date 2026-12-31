#!/bin/sh
# Cargo test runner: runs one test binary inside a private HOME, state directory and socket, so
# no test (unit or integration) reads or disturbs a running app or the user's real state.
# Used by scripts/test.sh through CARGO_TARGET_<TRIPLE>_RUNNER; not meant to be run by hand.
set -eu
# The tests are written for the common umask 022. Ubuntu's 002 makes every directory a test
# creates group-writable, and the client refuses a socket in such a directory.
umask 022
# One private root per test binary, created here with mktemp and removed here (exactly this path,
# never a pattern). TMPDIR points into it, so scratch directories of tests that do not declare
# `mod common;` are removed with it. tests/common adopts the root through SEYAL_TEST_ROOT.
# Hook and transcript confinement rejects symlink components, including macOS aliases for /tmp.
base=$(CDPATH='' cd -P -- "${TMPDIR:-/tmp}" && pwd -P)
# A Unix socket path must stay shorter than SUN_LEN (104 on macOS, including the NUL). The
# macOS per-user temporary directory is already long enough that a test subdirectory overflows
# that limit. `/tmp` resolves to `/private/tmp`, which leaves room, and `cd -P` drops the
# symlink so confinement still sees a physical path.
if [ "${#base}" -gt 40 ]; then
    short=$(CDPATH='' cd -P -- /tmp && pwd -P)
    if [ "${#short}" -lt "${#base}" ]; then
        base=$short
    fi
fi
root=$(mktemp -d "${base%/}/st.XXXXXX")
trap 'rm -rf "$root"' EXIT INT TERM
mkdir -p "$root/h" "$root/run" "$root/data" "$root/state" "$root/cfg" "$root/cache"
chmod 700 "$root" "$root/run"
: > "$root/.seyal-test-root" # the marker tests/common requires before it adopts or deletes inside a root
# Sessions a test started (shells writing their history on SIGHUP, helpers) can outlive the test
# binary and still create files in the root while the trap removes it ("Directory not empty"), so
# stop them first. `lsof +D` matches by inode: a process holding a file hard-linked into the root
# (a local clone shares objects) would match too. So a pid is signalled only when it is proven
# ours: its environment carries this root's SEYAL_TEST_ROOT (set below, inherited by what tests
# spawn; /proc on Linux, `ps eww` where the OS shows it), or, where the OS hides environments
# (recent macOS), its working directory is inside the root. Anything else is left alone.
ours() {
    if [ -r "/proc/$1/environ" ]; then
        tr '\0' '\n' < "/proc/$1/environ" 2>/dev/null | grep -qxF "SEYAL_TEST_ROOT=$root"
        return
    fi
    ps eww -p "$1" 2>/dev/null | grep -qF "SEYAL_TEST_ROOT=$root" && return 0
    lsof -a -d cwd -p "$1" -Fn 2>/dev/null | grep -qE "^n$root(/|\$)"
}
stop_ours() {
    if ! command -v lsof >/dev/null 2>&1; then
        echo "test-runner: lsof not found; leftover sessions are not stopped before $root is removed" >&2
        return 0
    fi
    n=0
    while held=$(lsof -t +D "$root" 2>/dev/null | grep -vx "$$" || true); [ -n "$held" ] && [ "$n" -lt 50 ]; do
        sig=TERM; [ "$n" -lt 5 ] || sig=KILL
        for pid in $held; do
            ours "$pid" || continue
            kill -$sig "$pid" 2>/dev/null || true
        done
        n=$((n + 1))
        sleep 0.1
    done
}
stop_ssh_fixture() {
    cidfile="$root/live-ssh.cid"
    if [ -f "$cidfile" ]; then
        cid=$(cat "$cidfile")
        case "$cid" in
            *[!0-9a-fA-F]*|'') ;;
            *)
                if [ "${#cid}" -eq 64 ] && command -v docker >/dev/null 2>&1; then
                    if ! docker stop -t 2 "$cid" >/dev/null 2>&1; then
                        echo "test-runner: could not stop owned SSH fixture $cid" >&2
                    fi
                fi
                ;;
        esac
    fi
}
trap 'stop_ours; stop_ssh_fixture; exit 130' INT TERM
rc=0
# Run from a pane of a Seyal app, the pane's identity and token must not reach the tests.
unset SEYAL_SESSION SEYAL_PANE SEYAL_PANE_TOKEN SEYAL_PANE_ROUTE SEYAL_PANE_CHANNEL SEYAL_CLI SEYAL_TOKEN
# A test pane must observe its own integration and pane_env choices, even when
# the runner itself was launched from an integrated terminal.
unset SEYAL_RUN SEYAL_AGENT SEYAL_AGENT_TOKEN SEYAL_SHELL_INTEGRATION
unset TERM_PROGRAM TERM_PROGRAM_VERSION CLAUDE_CODE_FORCE_TERMINAL_IMAGES
# ZDOTDIR is where zsh looks for its startup files instead of HOME, so an inherited one would
# make a shell started by a test read the caller's real configuration. It follows HOME here.
HOME="$root/h" ZDOTDIR="$root/h" TMPDIR="$root" SEYAL_TEST_ROOT="$root" XDG_RUNTIME_DIR="$root/run" XDG_DATA_HOME="$root/data" \
XDG_STATE_HOME="$root/state" XDG_CONFIG_HOME="$root/cfg" XDG_CACHE_HOME="$root/cache" KUBECONFIG="$root/h/.kube/config" \
SEYAL_STATE_DIR="$root/state" SEYAL_SOCKET="$root/run/core.sock" \
    "$@" || rc=$?
stop_ours
stop_ssh_fixture
# Tests that returned early because a tool or service is missing record a line through
# common::skipped. cargo hides passing output, so say it here and append to $SEYAL_SKIP_LOG
# (set by scripts/test.sh) for the run-wide count.
if [ -s "$root/skipped.log" ]; then
    echo "SEYAL-TEST-SKIPPED-SUMMARY: $(wc -l < "$root/skipped.log" | tr -d ' ') test(s) in this binary did not check their behaviour:" >&2
    sed 's/^/    /' "$root/skipped.log" >&2
    if [ -n "${SEYAL_SKIP_LOG:-}" ]; then cat "$root/skipped.log" >> "$SEYAL_SKIP_LOG"; fi
fi
# A shell that is still ending, and that `ours` could not tell, can write its history into HOME
# while the trap removes it ("Directory not empty"). Under another name its path leads nowhere.
mv "$root/h" "$root/h.done" 2>/dev/null || true
exit "$rc"
