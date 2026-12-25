#!/usr/bin/env python3
"""CI runs the same checks as `make check` (ARCH-F19-15).

Every command of the Makefile `check` recipe that runs a `scripts/<file>` (with its arguments and
leading `NAME=value` settings), `cargo fmt --check`, the `sh -n` syntax loop and every
`cargo clippy` invocation (target-shape flags, `-D` lints and the packages it covers) must also be
run by CI or extended CI, including their local reusable workflows and composite actions. A check added to
`make check` alone fails here.

What counts as a CI step that runs: a top-level `run:` key of a step (not `with: run:`), in a job
and step without `if:` (an `if:` mentioning `runner.os` is a platform filter and is fine), without
`continue-on-error: true`, with comments (`# ...`) removed, not ending in `|| true`, and not an
`echo`. Commands are compared as whole commands.

Limits (a reviewer must catch these): a command that is run but whose effect is neutralised some
other way (a script edited to exit 0, a `run:` that is never reached because of a job `needs:`
that cannot succeed), environment set elsewhere (`env:` blocks), and matrix variations.

Usage: check-ci-coverage.py [root] | --self-test
"""
import re
import sys
from pathlib import Path

FRAGMENTS = ["cargo fmt --check", "sh -n"]


def check_recipe(makefile):
    m = re.search(r"^check:\n((?:\t.*\n?)+)", makefile, re.M)
    return m.group(1) if m else ""


def segments(text):
    """Commands of a shell text: split on `&&`, `;` and newlines, redirects and `@` removed."""
    out = []
    for line in text.splitlines():
        for seg in re.split(r"&&|;", line):
            seg = re.sub(r"[0-9]?>\s*/dev/null|2>&1", "", seg).strip().lstrip("@").strip()
            if seg:
                out.append(seg)
    return out


def script_commands(text):
    """(env settings, script path, args) for each segment that runs a `scripts/...` file."""
    found = set()
    for seg in segments(text):
        words = seg.replace("'", " ").split()
        for i, w in enumerate(words):
            if re.fullmatch(r"scripts/[A-Za-z0-9_.-]+\.(?:sh|py)", w):
                env = frozenset(x for x in words[:i] if re.fullmatch(r"[A-Z_]+=\S+", x))
                found.add((env, w, tuple(words[i + 1 :])))
                break
    return found


def clippy_runs(text, workspace):
    """{(shape flags, -D lints): packages covered} over the `cargo clippy` commands of the text."""
    out = {}
    for seg in segments(text):
        for m in re.finditer(r"cargo clippy([^\n&|;']*)", seg):
            words = m.group(1).split()
            shape = frozenset(w for w in words if w in ("--no-default-features", "--all-targets", "--lib", "--bins"))
            lints = frozenset(f"-D {words[i + 1]}" for i, w in enumerate(words[:-1]) if w == "-D")
            pkgs = {words[i + 1] for i, w in enumerate(words[:-1]) if w in ("-p", "--package")}
            if "--workspace" in words:
                pkgs |= set(workspace)
            out.setdefault((shape, lints), set()).update(pkgs)
    return out


def ci_commands(ci, workflows=None, visited=None):
    """Commands in enabled jobs, including local reusable workflow calls."""
    workflows = workflows or {}
    visited = set() if visited is None else visited
    lines = [ln.rstrip() for ln in ci.splitlines()]
    cmds = []

    def follow(target):
        if target in workflows and target not in visited:
            visited.add(target)
            cmds.append(ci_commands(workflows[target], workflows, visited))

    jobs = [n for n, ln in enumerate(lines) if re.match(r"  [A-Za-z0-9_-]+:\s*$", ln)]
    for j, start in enumerate(jobs):
        end = jobs[j + 1] if j + 1 < len(jobs) else len(lines)
        body = lines[start + 1 : end]
        job_keys = {m.group(1): m.group(2).strip().strip("'\"") for ln in body if (m := re.match(r"    ([A-Za-z-]+):\s*(.*)$", ln))}
        # A job that skips pull requests still runs in the merge queue and on main, so it counts.
        # Only the bare expression, or that expression widened with `|| ...`, qualifies: `&& false` never runs.
        cond_job = job_keys.get("if", "")
        queue_job = cond_job == "github.event_name != 'pull_request'" or cond_job.startswith("github.event_name != 'pull_request' || ")
        # ci.yml's macOS job: `plan` turns it off only where the commit is tested elsewhere, and a failed plan runs it.
        queue_job = queue_job or cond_job == "${{ !cancelled() && needs.plan.outputs.macos != 'false' }}"
        if job_keys.get("continue-on-error", "").lower() == "true" or ("if" in job_keys and not queue_job):
            continue
        follow(job_keys.get("uses", ""))
        steps, cur = [], None
        for ln in body:
            if re.match(r"      - ", ln):
                cur = [ln]
                steps.append(cur)
            elif cur is not None:
                cur.append(ln)
        for step in steps:
            keys, k = {}, 0
            while k < len(step):
                m = re.match(r"(?:      - |        )([A-Za-z-]+):\s*(.*)$", step[k])
                k += 1
                if not m:
                    continue
                key, val = m.group(1), m.group(2)
                if key == "run" and val.strip() in ("|", ">", "|-", ">-") or re.fullmatch(r"\|[0-9+-]*|>[0-9+-]*", val.strip()):
                    block = []
                    while k < len(step) and (not step[k].strip() or len(step[k]) - len(step[k].lstrip()) > 8):
                        block.append(step[k])
                        k += 1
                    val = "\n".join(b for b in block if not b.strip().startswith("#"))
                keys[key] = val
            cond = keys.get("if", "").strip().strip("'\"")
            if keys.get("continue-on-error", "").strip("'\" ").lower() == "true":
                continue
            if cond and "runner.os" not in cond:
                continue
            follow(keys.get("uses", ""))
            if "run" not in keys:
                continue
            kept = []
            for seg in keys["run"].split("\n"):
                seg = re.sub(r"\s+#.*$", "", seg).strip()
                if not seg or seg.startswith("echo ") or re.search(r"\|\|\s*(true|:)\s*$", seg):
                    continue
                kept.append(seg)
            cmds.append("\n".join(kept))
    return "\n".join(cmds)


def composite_jobs(action):
    """Normalize composite steps to the same indentation as workflow job steps."""
    runs = re.search(r"^runs:[ \t]*\n((?:[ \t]+[^\n]*\n?|\n)*)", action, re.M)
    body = runs.group(1) if runs else ""
    if not re.search(r"^  using: ['\"]?composite['\"]?[ \t]*$", body, re.M):
        return ""
    steps = re.search(r"^  steps:[ \t]*\n((?: {4}[^\n]*\n?|\n)*)", body, re.M)
    if not steps:
        return ""
    return "jobs:\n  composite:\n    steps:\n" + "\n".join("  " + ln for ln in steps[1].splitlines()) + "\n"


def extended_entry(text):
    """Count an extended workflow only if it can start directly."""
    triggers = re.search(r"^on:[ \t]*\n((?: {2}[^\n]*\n?|\n)*)", text, re.M)
    if triggers and re.search(r"^  (schedule|workflow_dispatch):", triggers[1], re.M):
        return text
    return ""


def problems(makefile, ci, workspace=("seyal-protocol", "seyal-client", "seyal-browser", "seyal-core", "seyal-term"), *, extended="", workflows=None):
    recipe = check_recipe(makefile)
    if not recipe:
        return ["Makefile: no `check` recipe found"]
    visited = set()
    runs = "\n".join(ci_commands(entry, workflows, visited) for entry in (ci, extended))
    errs = []
    have = script_commands(runs)
    for env, script, args in sorted(script_commands(recipe), key=str):
        if script == "scripts/check-boundaries.py":
            continue  # runs inside check-independence.sh
        if not any(s == script and a == args and env <= e for e, s, a in have):
            errs.append(f"CI does not run `{' '.join([*sorted(env), script, *args])}`, which `make check` runs")
    errs += [f"CI does not run `{f}`, which `make check` runs" for f in FRAGMENTS if f in recipe and f not in runs]
    ci_clippy = clippy_runs(runs, workspace)
    for (shape, lints), pkgs in sorted(clippy_runs(recipe, workspace).items(), key=str):
        covered = ci_clippy.get((shape, lints), set())
        if not pkgs <= covered:
            errs.append(f"CI misses `cargo clippy` {sorted(shape)} {sorted(lints)} for {sorted(pkgs - covered)}, which `make check` runs")
    return errs


def self_test():
    mk = (
        "check:\n\t@sh scripts/a.sh\n\t@python3 -I scripts/b.py selftest >/dev/null && python3 -I scripts/b.py\n"
        "\t@$(ZIG) env LOCKED=1 sh scripts/c.sh\n"
        "\t@cargo clippy --workspace --lib --bins -- -D unreachable_pub\n\t@cargo clippy -p t --no-default-features -- -D warnings\n\nother:\n\t@echo\n"
    )
    W = ("p", "t")
    ok = (
        "jobs:\n  a:\n    runs-on: x\n    steps:\n"
        "      - uses: actions/checkout@abc\n        with: { persist-credentials: false }\n"
        "      - run: sh scripts/a.sh\n      - run: python3 scripts/b.py selftest && python3 scripts/b.py\n"
        "      - run: LOCKED=1 scripts/c.sh\n"
        "      - run: cargo clippy -p p --lib --bins -- -D unreachable_pub\n"
        "      - run: cargo clippy -p t --lib --bins -- -D unreachable_pub\n"
        "      - run: cargo clippy -p t --no-default-features -- -D warnings\n"
    )
    f = lambda text: problems(mk, text, W)
    assert f(ok) == [], f(ok)
    caller = "jobs:\n  checks:\n    uses: ./.github/workflows/checks.yml\n"
    reusable = {"./.github/workflows/checks.yml": "on:\n  workflow_call:\n" + ok}
    assert problems(mk, "jobs:", W, extended=caller, workflows=reusable) == []
    assert problems(mk, "jobs:", W, workflows=reusable), "an uncalled workflow provides no coverage"
    assert problems(mk, caller.replace("    uses:", "    if: false\n    uses:"), W, workflows=reusable)

    action = composite_jobs("runs:\n  using: composite\n  steps:\n    - shell: bash\n      run: sh scripts/a.sh\n")
    via_action = ok.replace("      - run: sh scripts/a.sh", "      - uses: ./.github/actions/hygiene")
    composites = {"./.github/actions/hygiene": action}
    assert problems(mk, via_action, W, workflows=composites) == []
    disabled = via_action.replace("      - uses: ./.github/actions/hygiene",
        "      - if: false\n        uses: ./.github/actions/hygiene")
    assert problems(mk, disabled, W, workflows=composites)
    assert extended_entry("on:\n  schedule:\n    - cron: '15 2 * * 3'\n" + caller)
    assert not extended_entry("on:\n  workflow_call:\n" + caller)
    bad = {
        "removed": ok.replace("      - run: sh scripts/a.sh\n", ""),
        "commented out": ok.replace("      - run: sh scripts/a.sh", "      # - run: sh scripts/a.sh"),
        "inline comment": ok.replace("      - run: sh scripts/a.sh", "      - run: true # sh scripts/a.sh"),
        "if false": ok.replace("      - run: sh scripts/a.sh", "      - if: false\n        run: sh scripts/a.sh"),
        "quoted if": ok.replace("      - run: sh scripts/a.sh", "      - if: 'false'\n        run: sh scripts/a.sh"),
        "expression if": ok.replace("      - run: sh scripts/a.sh", "      - if: ${{ 1 == 2 }}\n        run: sh scripts/a.sh"),
        "continue-on-error": ok.replace("      - run: sh scripts/a.sh", "      - continue-on-error: true\n        run: sh scripts/a.sh"),
        "or true": ok.replace("      - run: sh scripts/a.sh", "      - run: sh scripts/a.sh || true"),
        "echo": ok.replace("      - run: sh scripts/a.sh", "      - run: echo sh scripts/a.sh"),
        "with run": ok.replace("      - run: sh scripts/a.sh", "      - uses: x/y@abc\n        with:\n          run: sh scripts/a.sh"),
        "selftest only": ok.replace("python3 scripts/b.py selftest && python3 scripts/b.py", "python3 scripts/b.py selftest"),
        "env dropped": ok.replace("LOCKED=1 ", ""),
        "term clippy gone": ok.replace("      - run: cargo clippy -p t --lib --bins -- -D unreachable_pub\n", ""),
        "core clippy gone": ok.replace("      - run: cargo clippy -p p --lib --bins -- -D unreachable_pub\n", ""),
        "service-only gone": ok.replace("--no-default-features", "--all-targets"),
        "job continue-on-error": ok.replace("    runs-on: x\n", "    runs-on: x\n    continue-on-error: true\n"),
    }
    bad["job if on pull requests only"] = ok.replace("    runs-on: x\n", "    if: github.event_name == 'pull_request'\n    runs-on: x\n")
    for suffix, name in (("&& false", "job if never true"), ("&& github.event_name == 'schedule'", "job if only on schedule")):
        bad[name] = ok.replace("    runs-on: x\n", f"    if: github.event_name != 'pull_request' {suffix}\n    runs-on: x\n")
    for name, text in bad.items():
        assert f(text), f"{name} must be rejected"
    # Legal forms that must still pass.
    block = ok.replace("      - run: sh scripts/a.sh\n", "      - run: |2\n          sh scripts/a.sh\n          # a comment\n")
    assert f(block) == [], f(block)
    queue = ok.replace("    runs-on: x\n", "    if: github.event_name != 'pull_request' || contains(github.event.pull_request.labels.*.name, 'macos')\n    runs-on: x\n")
    assert f(queue) == [], f(queue)
    planned = ok.replace("    runs-on: x\n", "    if: ${{ !cancelled() && needs.plan.outputs.macos != 'false' }}\n    runs-on: x\n")
    assert f(planned) == [], f(planned)
    platform = ok.replace("      - run: sh scripts/a.sh", "      - if: runner.os == 'Linux'\n        run: sh scripts/a.sh")
    assert f(platform) == [], f(platform)
    assert problems("all:\n\t@x\n", ok, W), "a Makefile without a check recipe must fail"
    print("self-test ok: a missing, commented-out, disabled or weakened check is rejected")


def main():
    if sys.argv[1:] == ["--self-test"]:
        return self_test()
    root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent.parent
    members = re.search(r"members\s*=\s*\[([^\]]*)\]", (root / "Cargo.toml").read_text())
    workspace = re.findall(r'"([^"]+)"', members.group(1)) if members else []
    directory = root / ".github/workflows"
    extended = directory / "ci-extended.yml"
    workflows = {}
    for path in directory.glob("*.y*ml"):
        content = path.read_text()
        if re.search(r"^  workflow_call:\s*$", content, re.M):
            workflows[f"./.github/workflows/{path.name}"] = content
    for path in (root / ".github/actions").rglob("action.y*ml"):
        content = composite_jobs(path.read_text())
        if content:
            workflows[f"./{path.parent.relative_to(root).as_posix()}"] = content
    errs = problems(
        (root / "Makefile").read_text(),
        (directory / "ci.yml").read_text(),
        workspace,
        extended=extended_entry(extended.read_text()) if extended.is_file() else "",
        workflows=workflows,
    )
    for e in errs:
        print(e, file=sys.stderr)
    if not errs:
        print("ci coverage: CI runs every script and flag set of `make check`")
    return 1 if errs else 0


if __name__ == "__main__":
    sys.exit(main())
