#!/usr/bin/env python3
"""Judges a core-only test run (scripts/test-core-only.sh) against scripts/test-packs.txt.

With all six packs locked off by device policy, a test may fail only because it uses a pack, and
only when the failure itself says so: a `locked` refusal that names `packs.<id>`. Such a test is
listed as `<binary> <test> <pack> <subject|fixture>`: `subject` tests that pack, `fixture` tests
something else and uses the pack on the way. Everything else fails the run:

- a pack refusal that is not listed, or listed under another pack;
- any other failure that a normal run (no policy) does not have: core really needs a pack;
- a listed test that passes, fails for another reason or does not exist: the list may not rot;
- a test binary that ended without a result.

A failure that a normal run on the same machine has too is reported apart. It says something about
the machine, so nothing was learned about that test; it is never a reason to list it. An unexplained
failure is also run again alone with the packs off, and that second result counts; one that passes
then is printed as unsteady.

Usage: check-core-only.py <run.log> <again.log> <normal.log> <list> | --unexplained <run.log> | --self-test
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RUNNING = re.compile(r"\s*Running (?:unittests src/lib\.rs|tests/([\w-]+)\.rs) \(")
RESULT = re.compile(r"test (\S+)(?: - should panic)? \.\.\. (ok|FAILED|ignored)")
SKIP = re.compile(r"    ([\w:]+): ")


class Binary:
    def __init__(self):
        self.tests, self.output, self.skipped, self.done = {}, {}, set(), False


def parse(text):
    """{binary: Binary} of a cargo test log (stdout and stderr together). A test may run its own
    binary again, so inside the failure output only the names of failed tests start a section."""
    out, cur, section, details, skips = {}, None, None, False, False
    for line in text.splitlines():
        if m := RUNNING.match(line):
            # A binary may run several times (the normal run asks for one test at a time).
            cur = out.setdefault(m[1] or "lib", Binary())
            cur.done = False
            section, details, skips = None, False, False
        elif cur is None:
            continue
        elif line.startswith("SEYAL-TEST-SKIPPED-SUMMARY"):
            section, details, skips = None, False, True
        elif skips:
            if m := SKIP.match(line):
                cur.skipped.add(m[1])
        elif line.startswith("test result: "):
            cur.done = True
        elif details:
            m = re.fullmatch(r"---- (\S+) stdout ----", line)
            if m and cur.tests.get(m[1]) == "FAILED":
                section = cur.output.setdefault(m[1], [])
            elif section is not None:
                section.append(line)
        elif line == "failures:":
            details = True
        elif m := RESULT.match(line):
            cur.tests[m[1]] = m[2]
    return out


def refused_pack(lines):
    """The pack whose `locked` refusal is in the panic itself (not only somewhere in the output)."""
    text = "\n".join(lines).replace("\\", "")
    at = text.find("panicked at ")
    if at < 0 or "locked by device policy" not in text[at:]:
        return None
    m = re.search(r'"key":\s*"packs\.(\w+)"', text[at:])
    return m[1] if m else None


def panic_of(lines):
    """What the test said as it failed, on one line and cut short, for the report."""
    text = " ".join(line.strip() for line in lines if line.strip())
    at = text.find("panicked at ")
    # The names of the failed tests follow the last one's output.
    text = text[max(at, 0):].split(" failures: ")[0]
    return text if len(text) <= 1500 else text[:1500] + "…"


def failures(run):
    """(binary, test, refused pack or None) of every failed test."""
    for name, b in sorted(run.items()):
        for test, status in sorted(b.tests.items()):
            if status == "FAILED":
                yield name, test, refused_pack(b.output.get(test, []))


def second_try(run, again):
    """Puts the second result of each unexplained failure in place of the first. Returns the tests
    that passed then: they are not steady, which is no dependency on a pack."""
    unsteady = []
    for b, t, pack in list(failures(run)):
        status = again.get(b, Binary()).tests.get(t)
        if not pack and status:
            run[b].tests[t] = status
            run[b].output[t] = again[b].output.get(t, [])
            if status == "ok":
                unsteady.append(f"{b} {t}")
    return unsteady


def read_list(text):
    rows, errs = {}, []
    for n, line in enumerate(text.splitlines(), 1):
        words = line.split("#")[0].split()
        if not words:
            continue
        if len(words) != 4 or words[3] not in ("subject", "fixture"):
            errs.append(f"list line {n}: not `<binary> <test> <pack> <subject|fixture>`: {line}")
        elif (words[0], words[1]) in rows:
            errs.append(f"list line {n}: {words[0]} {words[1]} is listed twice")
        else:
            rows[words[0], words[1]] = words[2]
    return rows, errs


def judge(run, normal, rows, exists=lambda binary: True):
    """(problems, failures the machine has anyway, listed tests that skipped themselves)."""
    errs, machine, unjudged = [], [], []
    if not run:
        errs.append("no test binary ran")
    errs += [f"{b}: ended without a result" for b, r in sorted(run.items()) if not r.done]
    for b, t, pack in failures(run):
        listed = rows.get((b, t))
        if pack and listed is None:
            errs.append(f"not listed: {b} {t} {pack} <subject|fixture>")
        elif pack and listed != pack:
            errs.append(f"{b} {t}: listed for {listed}, refused by {pack}")
        elif pack:
            pass
        elif normal.get(b, Binary()).tests.get(t) == "FAILED":
            machine.append(f"{b} {t}")
            if listed:
                errs.append(f"{b} {t}: listed, but it fails without the policy too")
        else:
            errs.append(f"CORE NEEDS A PACK: {b} {t} fails with the packs off, without a pack refusal: "
                        + (panic_of(run[b].output.get(t, [])) or "it said nothing"))
    for (b, t), _ in sorted(rows.items()):
        if b not in run:
            if not exists(b):
                errs.append(f"{b} {t}: listed, but there is no such test binary")
            continue
        status = run[b].tests.get(t)
        if status is None and run[b].done:
            errs.append(f"{b} {t}: listed, but there is no such test")
        elif status == "ok" and t in run[b].skipped:
            unjudged.append(f"{b} {t}")
        elif status == "ok":
            errs.append(f"{b} {t}: listed, but it passes with the packs off; remove the line")
        elif status == "ignored":
            errs.append(f"{b} {t}: listed, but it is ignored")
    return errs, machine, unjudged


def self_test():
    refusal = (
        'thread \'x\' panicked at a.rs:1:1:\ncalled `Result::unwrap()` on an `Err` value: ErrorBody { code: "locked", '
        'message: "the Review pack is locked by device policy; only an administrator can change it '
        '{\\"key\\":\\"packs.review\\",\\"policy\\":\\"/etc/seyal/policy.json\\"}" }'
    )

    def log(result, why="", binary="tests/a.rs", skipped=False, end="test result: FAILED. 0 passed"):
        s = f"     Running {binary} (target/a)\n\nrunning 1 test\ntest t ... {result}\n"
        if why:
            s += f"\nfailures:\n\n---- t stdout ----\n{why}\n\n\nfailures:\n    t\n"
        s += end + "\n"
        return parse(s + ("SEYAL-TEST-SKIPPED-SUMMARY: 1\n    t: no tool\n" if skipped else ""))

    listed, errs = read_list("# c\n\na t review fixture # why\n")
    assert listed == {("a", "t"): "review"} and not errs
    assert read_list("a t review\n")[1] and read_list("a t review maybe\n")[1]
    assert read_list("a t review subject\na t remote subject\n")[1]
    pack, other = log("FAILED", refusal), log("FAILED", "thread 'x' panicked at a.rs:1:1:\nboom")
    ok, none = log("ok"), {}
    assert judge(pack, none, listed) == ([], [], [])
    assert judge(pack, none, {})[0], "an unlisted refusal"
    assert judge(pack, none, {("a", "t"): "remote"})[0], "listed for another pack"
    assert "CORE NEEDS A PACK" in judge(other, ok, {})[0][0]
    assert judge(other, ok, {})[0][0].endswith("panicked at a.rs:1:1: boom"), "it says why"
    assert "CORE NEEDS A PACK" in judge(other, none, {})[0][0], "never judged without a normal run"
    assert judge(other, other, {}) == ([], ["a t"], [])
    assert judge(other, other, listed)[0] and judge(other, ok, listed)[0], "listed for a wrong reason"
    assert judge(ok, none, listed)[0], "a listed test that passes"
    first = log("FAILED", "thread 'x' panicked at a.rs:1:1:\nslow")
    assert second_try(first, ok) == ["a t"] and judge(first, none, {}) == ([], [], [])
    first = log("FAILED", "thread 'x' panicked at a.rs:1:1:\nslow")
    assert not second_try(first, pack) and judge(first, none, listed) == ([], [], [])
    first = log("FAILED", refusal)
    assert not second_try(first, ok) and judge(first, none, {})[0], "a refusal needs no second try"
    assert judge(log("ok", skipped=True), none, listed) == ([], [], ["a t"])
    assert judge(log("ignored"), none, listed)[0]
    assert judge(ok, none, {("a", "gone"): "review"})[0] and judge(ok, none, {}) == ([], [], [])
    assert judge(ok, none, {("b", "t"): "review"}, lambda b: False)[0]
    assert judge(ok, none, {("b", "t"): "review"}) == ([], [], []), "a partial run"
    assert judge(log("ok", end="signal: 6"), none, {})[0], "a binary that died"
    assert judge(none, none, {})[0]
    noise = refusal + "\nthread 'x' panicked at a.rs:2:2:\n"
    quiet = "the Review pack is locked by device policy \"key\":\"packs.review\"\nthread 'x' panicked at a.rs:1:1:\nboom"
    assert refused_pack(noise.splitlines()) == "review"
    assert refused_pack(quiet.splitlines()) is None, "a refusal the test only printed explains nothing"
    twice = parse("     Running tests/a.rs (x)\ntest t ... FAILED\n     Running tests/a.rs (x)\ntest u ... ok\n")
    assert twice["a"].tests == {"t": "FAILED", "u": "ok"}, "one binary run test by test"
    assert list(log("FAILED", refusal, "unittests src/lib.rs")) == ["lib"]
    child = "thread 't' panicked at a.rs:1:1:\n\nrunning 1 test\ntest probe ... FAILED\n\nfailures:\n\n---- probe stdout ----\n"
    nested = log("FAILED", child + refusal + "\n\nfailures:\n    probe\n\ntest result: FAILED. 0 passed")
    assert list(failures(nested)) == [("a", "t", "review")], "a test that ran its own binary"
    print("core-only self-test ok")


def main(argv):
    if argv == ["--self-test"]:
        return self_test()
    if len(argv) == 2 and argv[0] == "--unexplained":
        for b, t, pack in failures(parse(Path(argv[1]).read_text(errors="replace"))):
            if not pack:
                print(b, t)
        return 0
    if len(argv) != 4:
        print(__doc__.splitlines()[-1], file=sys.stderr)
        return 2
    run, again, normal = (parse(Path(p).read_text(errors="replace")) for p in argv[:3])
    unsteady = second_try(run, again)
    rows, errs = read_list(Path(argv[3]).read_text())
    tests = ROOT / "crates/seyal-core/tests"
    found, machine, unjudged = judge(run, normal, rows, lambda b: b == "lib" or (tests / f"{b}.rs").is_file())
    errs += found
    count = {s: sum(v == s for b in run.values() for v in b.tests.values()) for s in ("ok", "FAILED", "ignored")}
    explained = sum(1 for *_, pack in failures(run) if pack)
    print(f"core-only: {len(run)} binaries, {count['ok']} passed, {count['FAILED']} failed "
          f"({explained} refused by a locked pack), {count['ignored']} ignored; {len(rows)} tests listed")
    for title, items in (
        ("failed once with the packs off and passed alone, so they are unsteady", unsteady),
        ("fail on this machine without the policy too, so nothing is known about them here", machine),
        ("are listed but skipped themselves for a missing tool", unjudged),
    ):
        if items:
            print(f"{len(items)} test(s) {title}:")
            print("\n".join(f"    {i}" for i in items))
    for e in errs:
        print(f"core-only: {e}", file=sys.stderr)
    print(f"core-only: {len(errs)} problem(s)")
    return 1 if errs else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
