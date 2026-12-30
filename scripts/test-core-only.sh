#!/bin/sh
# Core-only test run: the seyal-core unit and integration tests with all six packs locked off by a
# device policy, to find what core still needs from a pack. Linux only.
#   scripts/test-core-only.sh                       the whole suite
#   scripts/test-core-only.sh --test limits --lib   only these targets
# The policy is a root-owned /etc/seyal/policy.json that exists only inside a private mount
# namespace of this run: /etc is replaced there by a copy in memory. The machine's own /etc is
# never written. Needs root or passwordless sudo for the namespace; the tests run as an ordinary
# user (the caller, or $SEYAL_CORE_ONLY_USER when the caller is root).
# scripts/check-core-only.py judges the result against scripts/test-packs.txt.
set -eu
# The logs are read by scripts/check-core-only.py.
export CARGO_TERM_COLOR=never

# Tests that are about switching or locking packs, so they cannot run under a lock.
EXCLUDED="packs packs_core_only device_policy"
# As in `scripts/test.sh hosted`: a timing budget calibrated on a reference machine.
SKIP=the_daemon_meets_its_startup_latency_idle_flood_and_many_session_budgets

die() {
    echo "test-core-only: $*" >&2
    exit 2
}

case "${1:-}" in
--in-namespace)
    # Root, inside the new namespace: $2 is the namespace we came from, $3 the uid to go back to,
    # $4 and $5 how many files the caller may have open: now, and at most.
    shift
    outer=$1 uid=$2 soft=$3 hard=$4
    shift 4
    [ "$(id -u)" = 0 ] || die "the namespace step needs root"
    now=$(readlink /proc/self/ns/mnt) || die "cannot read the mount namespace"
    { [ -n "$outer" ] && [ "$now" != "$outer" ]; } || die "not in a mount namespace of our own; nothing was changed"
    # No mount made here may reach the machine, whatever the parent's propagation is.
    mount --make-rprivate / || die "cannot make the namespace private; nothing was changed"
    stage=$(mktemp -d "${TMPDIR:-/tmp}/seyal-core-only.XXXXXX")
    mount -t tmpfs -o mode=700 tmpfs "$stage" || { rmdir "$stage"; die "cannot mount a private directory; nothing was changed"; }
    mkdir "$stage/etc"
    cp -a /etc/. "$stage/etc/"
    chmod 755 "$stage/etc"
    rm -rf "$stage/etc/seyal"
    mkdir -m 755 "$stage/etc/seyal"
    cat > "$stage/etc/seyal/policy.json" <<'POLICY'
{"version":1,"organisation":"core-only test run","lock":{
"packs.review":"off","packs.remote":"off","packs.plugins":"off",
"packs.teamwork":"off","packs.automation":"off","packs.browser":"off"}}
POLICY
    chown -R 0:0 "$stage/etc/seyal"
    chmod 644 "$stage/etc/seyal/policy.json"
    mount --bind "$stage/etc" /etc || die "cannot place the policy; nothing was changed"
    # The mount on /etc keeps the copy; the staging directory itself is not needed any more.
    umount -l "$stage" && rmdir "$stage"
    # sudo may have set a lower limit than the caller's, which the largest tests run into.
    { ulimit -Hn "$hard" && ulimit -Sn "$soft"; } || die "cannot allow $soft to $hard open files, as the caller may have"
    if [ "$uid" = 0 ]; then exec "$@"; fi
    # sudo made these root's; a test that signs in to its own sshd uses them.
    name=$(id -un "$uid")
    exec setpriv --reuid "$uid" --regid "$(id -g "$uid")" --init-groups env "USER=$name" "LOGNAME=$name" "$@"
    ;;
--as-user)
    # Cargo's test runner when cargo itself runs as root.
    shift
    u=$SEYAL_CORE_ONLY_USER
    exec setpriv --reuid "$u" --regid "$(id -g "$u")" --init-groups \
        env "USER=$u" "LOGNAME=$u" "$(dirname "$0")/test-runner.sh" "$@"
    ;;
esac

[ "$(uname -s)" = Linux ] || die "Linux only (it needs a private mount namespace)"
cd "$(dirname "$0")/.."
for tool in unshare setpriv python3 cargo; do
    command -v "$tool" >/dev/null 2>&1 || die "$tool is needed"
done
uid=$(id -u)
if [ "$uid" = 0 ]; then
    user=${SEYAL_CORE_ONLY_USER:-}
    [ -n "$user" ] || die "running as root: name an ordinary user in SEYAL_CORE_ONLY_USER to run the tests"
    [ "$(id -u "$user")" != 0 ] || die "SEYAL_CORE_ONLY_USER must not be root"
    export SEYAL_CORE_ONLY_USER
    runner="$PWD/scripts/test-core-only.sh --as-user"
    sudo=
else
    sudo -n true 2>/dev/null || die "needs root or passwordless sudo to make a private mount namespace"
    runner="$PWD/scripts/test-runner.sh"
    sudo="sudo -n"
fi
python3 -I scripts/check-core-only.py --self-test

host=$(rustc -vV | sed -n 's/^host: //p')
var="CARGO_TARGET_$(printf %s "$host" | tr 'a-z-' 'A-Z_')_RUNNER"
if [ $# -eq 0 ]; then
    set -- --lib
    for f in crates/seyal-core/tests/*.rs; do
        t=$(basename "$f" .rs)
        case " $EXCLUDED " in *" $t "*) ;; *) set -- "$@" --test "$t" ;; esac
    done
fi
out=${CARGO_TARGET_DIR:-$PWD/target}/core-only
mkdir -p "$out"

# What the machine has in /etc/seyal, to show at the end that this run did not touch it.
machine() { find /etc/seyal -exec ls -ldn --time-style=full-iso {} + 2>/dev/null || true; }
before=$(machine)

# Runs a command in a private mount namespace with the policy in place, back as the caller.
locked() {
    # shellcheck disable=SC2086
    $sudo env "PATH=$PATH" "HOME=$HOME" "TMPDIR=${TMPDIR:-/tmp}" "$var=$runner" \
        ${CARGO_HOME:+"CARGO_HOME=$CARGO_HOME"} ${RUSTUP_HOME:+"RUSTUP_HOME=$RUSTUP_HOME"} \
        ${CARGO_TARGET_DIR:+"CARGO_TARGET_DIR=$CARGO_TARGET_DIR"} \
        ${SEYAL_BROWSER:+"SEYAL_BROWSER=$SEYAL_BROWSER"} \
        ${SEYAL_CORE_ONLY_USER:+"SEYAL_CORE_ONLY_USER=$SEYAL_CORE_ONLY_USER"} \
        unshare -m --propagation private \
        sh "$PWD/scripts/test-core-only.sh" --in-namespace "$(readlink /proc/self/ns/mnt)" "$uid" "$(ulimit -Sn)" "$(ulimit -Hn)" "$@"
}

echo "== build"
cargo test --release --locked -p seyal-core --test packs_core_only "$@" --no-run
echo "== the policy holds: packs.list must show six packs locked off"
locked cargo test --release --locked -p seyal-core --test packs_core_only -- \
    --ignored --exact the_machine_policy_locks_every_pack_off > "$out/policy.log" 2>&1 || {
    cat "$out/policy.log" >&2
    die "the packs are not off; no test was run"
}
grep -q '^test result: ok. 1 passed' "$out/policy.log" || die "the policy check did not run ($out/policy.log)"
grep '^test result' "$out/policy.log"

echo "== tests with every pack off (output in $out/run.log)"
locked cargo test --release --locked --no-fail-fast -p seyal-core "$@" -- --skip "$SKIP" > "$out/run.log" 2>&1 || true
[ "$(machine)" = "$before" ] || die "/etc/seyal on this machine changed during the run"

# A failure that is no pack refusal is run twice more, alone: with the packs still off, to tell a
# failure that repeats from one that does not, and without the policy, because one that fails there
# too says something about this machine (a missing tool, a container), not about core and its packs.
python3 -I scripts/check-core-only.py --unexplained "$out/run.log" > "$out/again.txt"
: > "$out/again.log"
: > "$out/normal.log"
while read -r target test; do
    case "$target" in lib) sel=--lib ;; *) sel="--test $target" ;; esac
    # shellcheck disable=SC2086
    locked cargo test --release --locked -p seyal-core $sel -- --exact "$test" >> "$out/again.log" 2>&1 < /dev/null || true
    # shellcheck disable=SC2086
    env "$var=$runner" cargo test --release --locked -p seyal-core $sel -- --exact "$test" >> "$out/normal.log" 2>&1 < /dev/null || true
done < "$out/again.txt"
python3 -I scripts/check-core-only.py "$out/run.log" "$out/again.log" "$out/normal.log" scripts/test-packs.txt
[ "$(machine)" = "$before" ] || die "/etc/seyal on this machine changed during the run"
