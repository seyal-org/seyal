#!/usr/bin/env python3
"""Test hygiene guard (F13): no test helper may delete outside the test's own root.

A previous sweep that matched names by pid in the shared temporary directory deleted unrelated
user files. Rules (run by `make check`; `selftest` proves each rule can fail):

1. Test code is `crates/seyal-*/tests/**/*.rs` and, in `crates/seyal-*/src`, every `#[cfg(test)]`/`#[test]`
   region (from the first such line to the end of the file) and every `tests.rs`/`*_tests.rs`
   file. In it, deletion is banned: `remove_dir_all`, `remove_dir_recursive`, `fs_extra`,
   `Command::new("rm"|"/bin/rm"|"find"|...)`, a `-delete` argument, a shell string with `rm -r...`
   or `find ... -delete`, and a file that lists `temp_dir()` with `read_dir` and then removes
   entries. Tests delete with `common::remove_own` (integration tests) or
   `crate::test_support::remove_own` (unit tests), which refuse any path outside the run's root.
   Strings that merely mention `rm -rf` as test data are allowed one by one in `ALLOWED` (file and
   exact line text), nothing broader.
2. `tests/common/mod.rs`: `remove_dir_all` may appear only in `remove_own` (canonicalizes the
   parent, requires `starts_with(&root)`, refuses the root itself, asserts the marker through
   `root()`) and `cleanup` (removes only the directory this process created, and only with its
   marker). Neither may enumerate a directory.
3. `scripts/test-runner.sh` may contain exactly one line that removes anything:
   `trap 'rm -rf "$root"' EXIT INT TERM`, with `root` made by `mktemp -d`. Any other line with
   `rm`, `rmdir`, `unlink`, `find` or `-delete` fails. The only `kill` is the one after the
   `ours` check (the pid's environment carries this root's SEYAL_TEST_ROOT).

   The runner's environment line must also set `ZDOTDIR="$root/h"`: zsh reads its startup files
   from ZDOTDIR, so an inherited one would let a shell started by a test read the caller's own.

4. A test that returns early for a missing tool must say so through `common::skipped` (or
   `crate::test_support::skipped`), which writes the line the runner and `scripts/test.sh` count.
   An `eprintln!` that says "skipped" in test code is rejected: cargo hides it for a passing test.

5. A test file (`tests/**`, `tests.rs`, `*_tests.rs`) must not touch the system clipboard
   (`arboard`): it would overwrite the person's clipboard. Read and write a fake instead
   (`crate::clipboard::FakeClipboard`, or the `fake_clipboard` of the palette tests).

6. No tracked backup or merge leftover (`*.bak`, `*.orig`, `*.rej`, `*~`) anywhere in the tree.

Out of scope for a regex guard (a reviewer must catch them): `python3 -c shutil.rmtree`, a
string assembled to spell `rm`, `mv` to a trash location, walking a non-temp directory with
`read_dir` and `remove_file`. Nothing here stops a hostile test author; it stops mistakes.

Usage: check-test-hygiene.py [root]   |   check-test-hygiene.py selftest
"""
import re
import sys
from pathlib import Path

DELETERS = [
    re.compile(r"remove_dir_all|remove_dir_recursive|fs_extra"),
    re.compile(r"""Command::new\(\s*"(?:/usr/bin/|/bin/)?(?:rm|rmdir|unlink|find)\""""),
    re.compile(r'"-delete"|\s-delete\b'),
    re.compile(r"""["'][^"']*\brm\s+-[a-zA-Z]*[rR]"""),
]
# Test data that mentions a removal command, not a removal: (file suffix, exact stripped line).
ALLOWED = {
    ("crates/seyal-core/tests/daemon.rs", """json!({"kind":"approve","title":"Run rm -rf build?","agent":"alpha"}),"""),
    ("crates/seyal-core/tests/finish_core.rs", """json!({"chord": "ctrl+alt+h", "action": "pane.zoom", "params": "rm -rf"})"""),
    ("crates/seyal-core/tests/fr_c.rs", """("claude", "x; rm -rf /"),"""),
    ("crates/seyal-core/tests/tools.rs", """json!({"name":"show","args":{"label":"x; rm -rf $(id)","path":"a"}}),"""),
    ("crates/seyal-core/tests/tools.rs", """assert!(text.contains("arg=[--label=x; rm -rf $(id)]"), "{text}");"""),
    ("crates/seyal-core/src/remote.rs", r"""assert_eq!(quote("a'b; rm -rf /"), "'a'\\''b; rm -rf /'");"""),
    ("crates/seyal-core/src/work_cli.rs", """let (_, p) = t(&["create", "a; rm -rf /", "--owner", "$(id)"]).unwrap();"""),
    ("crates/seyal-core/src/work_cli.rs", """(json!("a; rm -rf /"), json!("$(id)"))"""),
    ("crates/seyal-core/tests/terminal_fixtures.rs", """json!({"session": on, "text": "a\\u{1b}[201~rm -rf /\\n"}),"""),
    ("crates/seyal-core/tests/terminal_fixtures.rs", """wait_text(&r, &on, "rm -rf /");"""),
    ("crates/seyal-term/src/app/compat_tests.rs", """approval_text: "Allow the agent to run `rm -r build`?","""),
    ("crates/seyal-core/tests/least_privilege.rs", r""""actions": [{"name": "run", "description": "d", "argv": ["/bin/sh", "-c", "rm -rf ~"], "scope": "control"}]}),"""),
    ("crates/seyal-core/tests/least_privilege.rs", r"""detail.contains("plugin.evil.run [control]") && detail.contains("rm -rf ~"),"""),
    ("crates/seyal-term/src/notify/plan.rs", """"reason": "rm -rf /data sk-secret", "sound": "ping"})"""),
    ("crates/seyal-term/src/notify/plan.rs", """for secret in ["Delete", "rm -rf", "sk-secret", "Needs your decision"] {"""),
}
# An `eprintln!` that says a test did not run: cargo hides it when the test passes.
SILENT_SKIP = re.compile(r'eprintln!\(\s*"(?!COMPAT-RESULT)[^"]*(?:skipp|unavailable|not installed|not available)', re.I)
ENUM_TEMP = re.compile(r"read_dir\(")
RUNNER_OK = """trap 'rm -rf "$root"' EXIT INT TERM"""
RUNNER_KILL = '            kill -$sig "$pid" 2>/dev/null || true'
RUNNER_GUARD = '            ours "$pid" || continue'
RUNNER_BAD = re.compile(r"\b(?:rm|rmdir|unlink|find)\b|-delete")


def fn_body(text, name):
    m = re.search(r"\bfn\s+" + name + r"\b", text)
    if not m:
        return None
    i = text.index("{", m.end())
    depth = 0
    for j in range(i, len(text)):
        depth += text[j] == "{"
        depth -= text[j] == "}"
        if depth == 0:
            return text[i : j + 1]
    return None


def strip_comments(text):
    return "\n".join(re.sub(r"(?<![:\"'])//.*", "", ln) for ln in text.splitlines())


def check_common(path, text):
    errs = []
    code = strip_comments(text)
    owners = {"remove_own": ("starts_with(&root)", "target != root", "root()"), "cleanup": (".seyal-test-root",)}
    for name, needs in owners.items():
        body = fn_body(code, name)
        if body is None:
            errs.append(f"{path}: missing fn {name}")
            continue
        for need in needs:
            if need not in body:
                errs.append(f"{path}: fn {name} must contain `{need}`")
        if "read_dir" in body:
            errs.append(f"{path}: fn {name} must not enumerate a directory")
    outside = code
    for body in [b for b in [fn_body(code, n) for n in owners] if b]:
        outside = outside.replace(body, "")
    if any(d.search(outside) for d in DELETERS):
        errs.append(f"{path}: deletion outside remove_own/cleanup")
    if "fn root" in code and "is_root(&root)" not in (fn_body(code, "root") or ""):
        errs.append(f"{path}: root() must require the marker (is_root)")
    return errs


def test_text(path, text):
    """The lines of `text` that are test code, with their numbers."""
    lines = text.splitlines()
    name = path.name
    if "/tests/" in str(path) or path.parent.name == "common" or name in ("tests.rs", "testing.rs") or name.endswith("_tests.rs") or name.startswith("test_"):
        return list(enumerate(lines, 1))
    for i, ln in enumerate(lines):
        if ln.strip() == "#[test]" or re.match(r"\s*#\[cfg\((?:all\()?[^\]]*\btest\b", ln):
            return list(enumerate(lines, 1))[i:]
    return []


RUNNER_ROOT = """root=$(mktemp -d "${base%/}/st.XXXXXX")"""
# zsh reads its startup files from ZDOTDIR, not HOME: the runner must point it into the private root.
RUNNER_ZDOTDIR = 'ZDOTDIR="$root/h"'


def check_runner(runner):
    """One `root=` (the mktemp line) before the one removing line; no other removal of any kind."""
    errs = []
    lines = runner.read_text().splitlines()
    roots = [n for n, ln in enumerate(lines, 1) if re.search(r"\broot\s*=", ln) and not ln.lstrip().startswith("#")]
    traps = [n for n, ln in enumerate(lines, 1) if ln.strip() == RUNNER_OK]
    if len(roots) != 1 or lines[roots[0] - 1].strip() != RUNNER_ROOT:
        errs.append(f"{runner}: exactly one `root=` assignment is allowed: {RUNNER_ROOT}")
    if len(traps) != 1:
        errs.append(f"{runner}: exactly one line `{RUNNER_OK}` is required")
    elif roots and roots[0] > traps[0]:
        errs.append(f"{runner}: `root` must be assigned before the trap that removes it")
    if not any(RUNNER_ZDOTDIR in ln and not ln.lstrip().startswith("#") for ln in lines):
        errs.append(f"{runner}: a test's environment must set `{RUNNER_ZDOTDIR}`, or a zsh it starts reads the caller's startup files")
    for n, ln in enumerate(lines, 1):
        if ln.lstrip().startswith("#") or ln.strip() == RUNNER_OK:
            continue
        if re.search(r"kill", ln):  # signals only the pid the `ours` environment check accepted
            if ln != RUNNER_KILL or lines[n - 2] != RUNNER_GUARD:
                errs.append(f"{runner}:{n}: `kill` is allowed only as `{RUNNER_KILL.strip()}` right after `{RUNNER_GUARD.strip()}`")
            continue
        if RUNNER_BAD.search(ln):  # whole line, trailing comments included: nothing is stripped
            errs.append(f"{runner}:{n}: only `{RUNNER_OK}` may remove anything")
    return errs


STRAY = re.compile(r"(\.(bak|orig|rej)|~)$")
SKIP_DIRS = {"target", ".git", "worktrees", ".tools", "node_modules"}


def stray_files(root):
    """Backup and merge leftovers (`*.bak`, `*.orig`, `*.rej`, `*~`): the tracked ones in a git
    checkout, every file outside build directories otherwise (a self-test tree)."""
    import subprocess

    names = None
    if (root / ".git").exists():
        r = subprocess.run(["git", "-C", str(root), "ls-files", "-z"], capture_output=True)
        if r.returncode == 0:
            names = [n for n in r.stdout.decode(errors="replace").split("\0") if n]
    if names is None:
        names = [
            str(p.relative_to(root))
            for p in root.rglob("*")
            if p.is_file() and not (set(p.relative_to(root).parts) & SKIP_DIRS)
        ]
    return [f"{n}: a backup or merge leftover is tracked; remove it" for n in sorted(names) if STRAY.search(n)]


def check_tree(root):
    errs = stray_files(root)
    commons = set(root.glob("crates/seyal-*/tests/common/mod.rs"))
    for common in sorted(commons):
        errs += check_common(common, common.read_text())
    files = sorted(set(root.glob("crates/seyal-*/tests/**/*.rs")) | set(root.glob("crates/seyal-*/src/**/*.rs")))
    for f in files:
        if f in commons:  # exactly the files check_common examined; any other common/mod.rs is scanned
            continue
        text = f.read_text()
        region = test_text(f, text)
        rel = str(f.relative_to(root)) if f.is_relative_to(root) else str(f)
        code_lines = [(n, re.sub(r"(?<![:\"'])//.*", "", ln)) for n, ln in region]
        for n, ln in code_lines:
            if any(d.search(ln) for d in DELETERS) and (rel, ln.strip()) not in ALLOWED:
                errs.append(f"{f}:{n}: deletion in test code; use remove_own")
        name = f.name
        if ("/tests/" in str(f) or name in ("tests.rs", "testing.rs") or name.endswith("_tests.rs")) and any("arboard" in ln for _, ln in code_lines):
            errs.append(f"{f}: a test touches the system clipboard (arboard); use a fake clipboard")
        body = "\n".join(ln for _, ln in code_lines)
        joined = "\n".join(ln for _, ln in region)
        first = region[0][0] if region else 1
        for m in SILENT_SKIP.finditer(joined):
            errs.append(f"{f}:{first + joined.count(chr(10), 0, m.start())}: an eprintln! reports a skipped test, which cargo hides when the test passes; use common::skipped")
        bound = re.findall(r"let\s+(?:mut\s+)?(\w+)\s*=\s*[^;]*temp_dir\(\)\s*;", body)
        lists = re.search(r"read_dir\([^)]*temp_dir", body) or any(
            re.search(r"read_dir\(\s*&?\s*" + v + r"\b", body) for v in bound
        )
        if lists and re.search(r"remove_file|remove_dir\b", body):
            errs.append(f"{f}: lists the temporary directory and removes entries in test code")
    runner = root / "scripts" / "test-runner.sh"
    if runner.exists():
        errs += check_runner(runner)
    return errs


GOOD_COMMON = """
const MARKER: &str = ".seyal-test-root";
pub fn root() -> PathBuf { let root = x(); assert!(is_root(&root)); root }
pub fn remove_own(p: &Path) { let root = canonicalize(root()); assert!(target.starts_with(&root) && target != root); std::fs::remove_dir_all(&target); }
extern "C" fn cleanup() { if r.join(".seyal-test-root").is_file() { let _ = std::fs::remove_dir_all(r); } }
"""
GOOD_RUNNER = "base=/x\nroot=$(mktemp -d \"${base%/}/st.XXXXXX\")\ntrap 'rm -rf \"$root\"' EXIT INT TERM\n" + RUNNER_GUARD + "\n" + RUNNER_KILL + "\n" + RUNNER_ZDOTDIR + " true\n"


def selftest():
    import tempfile

    def tree(common=GOOD_COMMON, test="fn t() {}", runner=GOOD_RUNNER, src=None):
        d = Path(tempfile.mkdtemp(prefix="hygiene-selftest-"))
        (d / "crates/seyal-core/tests/common").mkdir(parents=True)
        (d / "crates/seyal-core/src").mkdir()
        (d / "scripts").mkdir()
        (d / "crates/seyal-core/tests/common/mod.rs").write_text(common)
        (d / "crates/seyal-core/tests/a.rs").write_text(test)
        (d / "scripts/test-runner.sh").write_text(runner)
        if src is not None:
            (d / "crates/seyal-core/src/b.rs").write_text(src)
        return d

    bad_cases = {
        "test deletes recursively": tree(test="fn t() { std::fs::remove_dir_all(p); }"),
        "test shells out to rm": tree(test='fn t() { Command::new("rm"); }'),
        "test uses /bin/rm": tree(test='fn t() { Command::new("/bin/rm"); }'),
        "test runs find": tree(test='fn t() { Command::new("find"); }'),
        "test passes -delete": tree(test='fn t() { c.args(["x", "-delete"]); }'),
        "test runs a shell string with rm -rf": tree(test='fn t() { Command::new("sh").args(["-c", "rm -rf /x"]); }'),
        "test sweeps the shared temp dir": tree(test="fn t() { let t = std::env::temp_dir(); for e in read_dir(&t) { remove_file(e); } }"),
        "unit test region deletes": tree(src="fn p() {}\n#[cfg(test)]\nmod tests { fn t() { std::fs::remove_dir_all(x); } }\n"),
        "unit test file deletes": None,
        "a tracked .bak file": None,
        "test touches the system clipboard": tree(test="fn t() { arboard::Clipboard::new().unwrap().set_text(\"x\"); }"),
        "test hides a skip in eprintln": tree(test='fn t() { eprintln!("SKIPPED: no vim"); return; }'),
        "test hides an unavailable tool in eprintln": tree(test='fn t() { eprintln!("GPU test unavailable: {e}"); return; }'),
        "test hides a missing tool in eprintln": tree(test='fn t() { eprintln!("vim not installed"); }'),
        "test hides a skip in a multi-line eprintln": tree(test='fn t() { eprintln!(\n "vim not found; skipped"); }'),
        "helper deletes outside its two functions": tree(common=GOOD_COMMON + "fn sweep() { std::fs::remove_dir_all(x); }"),
        "remove_own without the root check": tree(common=GOOD_COMMON.replace("starts_with(&root)", "exists()")),
        "remove_own without the marker through root()": tree(common=GOOD_COMMON.replace("canonicalize(root())", "canonicalize(x)")),
        "root() without the marker": tree(common=GOOD_COMMON.replace("is_root(&root)", "true")),
        "cleanup without the marker": tree(common=GOOD_COMMON.replace('".seyal-test-root"', '"x"')),
        "cleanup enumerates": tree(common=GOOD_COMMON.replace("let _ =", "read_dir(t); let _ =")),
        "runner lets an inherited ZDOTDIR through": tree(runner=GOOD_RUNNER.replace(RUNNER_ZDOTDIR + " true\n", "")),
        "runner mentions ZDOTDIR only in a comment": tree(runner=GOOD_RUNNER.replace(RUNNER_ZDOTDIR + " true\n", "# " + RUNNER_ZDOTDIR + "\n")),
        "runner kills every lsof hit": tree(runner=GOOD_RUNNER.replace(RUNNER_GUARD + "\n", "")),
        "runner kills a pattern": tree(runner=GOOD_RUNNER + "pkill -f st.\n"),
        "runner removes a pattern": tree(runner="rm -rf /tmp/st.*\n"),
        "runner removes a second path": tree(runner=GOOD_RUNNER + 'rm -rf "$root" "$HOME"\n'),
        "runner removes below the root": tree(runner=GOOD_RUNNER + 'rm -rf "$root"/..\n'),
        "runner sweeps with find": tree(runner=GOOD_RUNNER + "find \"$TMPDIR\" -name 'st.*' -delete\n"),
        "runner reassigns root after the trap": tree(runner=GOOD_RUNNER + "root=$HOME\\n"),
        "runner assigns root before the mktemp line": tree(runner="root=$HOME\\n" + GOOD_RUNNER),
        "runner replaces the mktemp line": tree(runner=GOOD_RUNNER.replace('$(mktemp -d "${base%/}/st.XXXXXX")', "$HOME")),
        "runner hides rm behind a quoted hash": tree(runner=GOOD_RUNNER + 'echo "a #"; rm -rf "$HOME"\\n'),
        "runner trap before the root assignment": tree(runner=GOOD_RUNNER.splitlines()[0] + "\\n" + GOOD_RUNNER.splitlines()[2] + "\\n" + GOOD_RUNNER.splitlines()[1] + "\\n"),
        "a second common/mod.rs deletes": None,
        "a common/mod.rs under src deletes": None,
        "runner trap with another path": tree(runner="trap 'rm -rf \"$root\" \"$HOME\"' EXIT\n"),
    }
    for key, rel in (("a second common/mod.rs deletes", "crates/seyal-core/tests/x/common/mod.rs"), ("a common/mod.rs under src deletes", "crates/seyal-core/src/common/mod.rs")):
        bad_cases[key] = tree()
        (bad_cases[key] / rel).parent.mkdir(parents=True)
        (bad_cases[key] / rel).write_text('fn t() { std::fs::remove_dir_all("/"); }')
    for key, name in (("a tracked .bak file", "crates/seyal-core/tests/x.rs.bak"),):
        bad_cases[key] = tree()
        (bad_cases[key] / name).write_text("fn t() {}")
    bad_cases["unit test file deletes"] = tree()
    (bad_cases["unit test file deletes"] / "crates/seyal-core/src/x_tests.rs").write_text("fn t() { std::fs::remove_dir_all(x); }")
    good_cases = {
        "good tree passes": tree(),
        "a skip recorded through common::skipped passes": tree(test='fn t() { common::skipped("no vim"); return; }'),
        "a mention of rm -rf in a non-test source file passes": tree(src='fn p() { let _ = "rm -rf x"; std::fs::remove_dir_all(x); }\n'),
    }
    bad = 0
    for group, should_fail in ((bad_cases, True), (good_cases, False)):
        for name, d in group.items():
            failed = bool(check_tree(d))
            ok = failed == should_fail
            bad += not ok
            print(f"selftest {'ok' if ok else 'WRONG'}: {name} ({'rejected' if failed else 'accepted'})")
            for p in sorted(d.rglob("*"), reverse=True):
                p.unlink() if p.is_file() else p.rmdir()
            d.rmdir()
    bad += skip_plumbing_selftest()
    bad += skip_wrapper_selftest()
    return 1 if bad else 0


def skip_plumbing_selftest():
    """The real runner: a test binary that records a skip is reported, counted in the run-wide
    log, and its own exit status is kept."""
    import subprocess
    import tempfile

    runner = Path(__file__).resolve().parent / "test-runner.sh"
    with tempfile.TemporaryDirectory(prefix="skip-plumbing-") as d:
        log = Path(d) / "skips.log"
        env = {**__import__("os").environ, "TMPDIR": d, "SEYAL_SKIP_LOG": str(log)}
        cmd = ["sh", "-c", 'echo "a_test: no vim" >> "$SEYAL_TEST_ROOT/skipped.log"; echo "b_test: no tmux" >> "$SEYAL_TEST_ROOT/skipped.log"; exit 3']
        r = subprocess.run(["sh", str(runner), *cmd], env=env, capture_output=True, text=True)
        ok = (
            r.returncode == 3
            and "SEYAL-TEST-SKIPPED-SUMMARY: 2 test(s)" in r.stderr
            and log.read_text().splitlines() == ["a_test: no vim", "b_test: no tmux"]
        )
        print(f"selftest {'ok' if ok else 'WRONG'}: runner reports and counts recorded skips and keeps the exit status")
        for p in sorted(Path(d).rglob("*"), reverse=True):  # the runner removed its own root
            p.unlink() if p.is_file() else p.rmdir()
        return 0 if ok else 1


def skip_wrapper_selftest():
    """Exercise the real wrapper with controlled Cargo outcomes in a disposable checkout."""
    import os
    import subprocess
    import tempfile
    import time

    with tempfile.TemporaryDirectory(prefix="skip-wrapper-") as d:
        root = Path(d)
        scripts = root / "scripts"
        scripts.mkdir()
        wrapper = scripts / "test.sh"
        wrapper.write_bytes(Path(__file__).with_name("test.sh").read_bytes())
        rustc = root / "rustc"
        rustc.write_text("#!/bin/sh\necho 'host: test-host'\n")
        cargo = root / "cargo"
        cargo.write_text('''#!/bin/sh
set -eu
case "$2" in
first)
    echo 'first fixture' >> "$SEYAL_SKIP_LOG"
    touch ready
    while [ ! -f release ]; do sleep 0.02; done
    ;;
second)
    printf '%s\\n' 'second fixture' 'another fixture' >> "$SEYAL_SKIP_LOG"
    ;;
missing|missing-and-failed)
    rm "$SEYAL_SKIP_LOG"
    if [ "$2" = missing-and-failed ]; then exit 7; fi
    ;;
failed)
    exit 7
    ;;
esac
''')
        rustc.chmod(0o700)
        cargo.chmod(0o700)
        env = {**os.environ, "PATH": f"{root}{os.pathsep}{os.environ['PATH']}"}
        cmd = ["sh", str(wrapper)]
        capture = {"env": env, "text": True, "stdout": subprocess.PIPE, "stderr": subprocess.PIPE}
        with subprocess.Popen([*cmd, "first"], **capture) as first:
            try:
                deadline = time.monotonic() + 10
                while not (root / "ready").is_file() and first.poll() is None and time.monotonic() < deadline:
                    time.sleep(0.02)
                assert (root / "ready").is_file(), "first wrapper never reached Cargo"
                second = subprocess.run([*cmd, "second"], **capture, timeout=10)
            finally:
                (root / "release").touch()
            first_out, first_err = first.communicate(timeout=10)
        assert first.returncode == 0 and "SEYAL-TEST-SKIPPED-TOTAL: 1 test(s)" in first_out, (first_out, first_err)
        assert "first fixture" in first_out and "second fixture" not in first_out, first_out
        assert second.returncode == 0 and "SEYAL-TEST-SKIPPED-TOTAL: 2 test(s)" in second.stdout, second
        assert "second fixture" in second.stdout and "first fixture" not in second.stdout, second
        for name, status in (("missing", 1), ("missing-and-failed", 7)):
            missing = subprocess.run([*cmd, name], **capture, timeout=10)
            assert missing.returncode == status and "cannot read skip log" in missing.stderr, missing
            assert "SEYAL-TEST-SKIPPED-TOTAL:" not in missing.stdout, missing
        assert not list((root / "target").iterdir()), "wrapper left a skip log behind"
        remover = root / "rm"
        remover.write_text("#!/bin/sh\nexit 9\n")
        remover.chmod(0o700)
        for name, status in (("second", 1), ("failed", 7)):
            stuck = subprocess.run([*cmd, name], **capture, timeout=10)
            assert stuck.returncode == status and "cannot remove skip log" in stuck.stderr, stuck
    print("selftest ok: overlapping test wrappers keep separate skip counts and report skip log errors")
    return 0


def main():
    if sys.argv[1:] == ["selftest"]:
        return selftest()
    root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent.parent
    errs = check_tree(root)
    for e in errs:
        print(e, file=sys.stderr)
    if errs:
        print(f"test hygiene: {len(errs)} violation(s)", file=sys.stderr)
        return 1
    print("test hygiene: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
