#!/bin/sh
# F14 compatibility matrix: records the environment, runs the compatibility tests and prints a
# markdown report. Programs that are missing show as "not-available", never as a pass.
#   scripts/compat-matrix.sh > docs/compat-results-<platform>.md
# Hermetic: every test binary runs through scripts/test-runner.sh (private HOME, state, socket).
set -eu
cd "$(dirname "$0")/.."
ver() { # name, command...
    n=$1; shift
    if command -v "$1" >/dev/null 2>&1; then
        v=$("$@" 2>&1 </dev/null | grep -v WARNING | head -n 1 || true)
        printf '| %s | %s |\n' "$n" "${v:-installed, no version output}"
    else
        printf '| %s | not available |\n' "$n"
    fi
}
echo "# Compatibility run"
echo
echo "- Date (UTC): $(date -u +%Y-%m-%dT%H:%MZ)"
if [ -n "${COMPAT_COMMIT:-}" ]; then
    echo "- Commit: $COMPAT_COMMIT"
elif git rev-parse HEAD >/dev/null 2>&1; then
    echo "- Commit: $(git rev-parse HEAD)$(git diff --quiet || echo ' (+ uncommitted changes)')"
else
    echo "- Commit: unknown (no git metadata)"
fi
echo "- Platform: $(uname -srm)"
echo "- rustc: $(rustc --version)"
echo "- VT engine: libghostty-vt $(awk '/name = "libghostty-vt"$/{getline; gsub(/[^0-9.]/,"",$3); print $3; exit}' Cargo.lock) (Cargo.lock)"
echo "- Input method: scripted (session actions and winit-level IME commits); no OS input method or keyboard layout was exercised"
echo
echo "| Program | Version |"
echo "| --- | --- |"
ver vim vim --version
ver nvim nvim --version
ver less less --version
ver top true
ver htop htop --version
ver tmux tmux -V
ver git git --version
ver bash bash --version
ver zsh zsh --version
ver fish fish --version
( HOME=$(mktemp -d); ver "claude (not run live: needs an account)" claude --version ) # subshell: a POSIX sh keeps HOME= before a function call
( HOME=$(mktemp -d); ver "codex (not run live: needs an account)" codex --version ) # subshell: a POSIX sh keeps HOME= before a function call
echo
out=$(mktemp)
status=0
export CARGO_TERM_COLOR=never
for t in compat compat_pty compat_screen compat_apps; do
    scripts/test.sh --release --locked -p seyal-core --test "$t" -- --nocapture --test-threads=4 >>"$out" 2>&1 || status=1
done
scripts/test.sh --release --locked -p seyal-term --bins compat_tests -- --nocapture >>"$out" 2>&1 || status=1
echo "## Tests"
echo
echo "A test of a program that is not installed reports ok but is listed as not-available below; that is not a pass."
echo
echo "| Test | Result |"
echo "| --- | --- |"
sed -n 's/^test \(.*\) \.\.\. \(.*\)$/| `\1` | \2 |/p' "$out" | sort
echo
echo "## Programs (from COMPAT-RESULT lines)"
echo
echo "| Id | Result | Detail |"
echo "| --- | --- | --- |"
sed -n 's/^COMPAT-RESULT \([^ ]*\) \([^ ]*\) \(.*\)$/| \1 | \2 | \3 |/p' "$out" | sort -u
echo
grep -E '^test result' "$out" | sed 's/^/- /'
rm -f "$out"
exit $status
