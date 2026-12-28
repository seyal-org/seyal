#!/usr/bin/env python3
"""Supply-chain gates, all local (docs/engineering.md "Supply chain").

  static      workflow hardening, unsafe boundary, exception ledger. No network, no extra tools.
  tools       cargo-deny (advisories, licences, bans, sources), cargo-audit, gitleaks, actionlint.
              A missing tool fails with its install command; nothing is skipped silently.
  self-test   negative and positive fixtures: each gate must reject its bad input.

Run: python3 -I scripts/supply-chain.py static|tools|self-test|all [--skip-audit]
"""
import datetime
import os
import pathlib
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
import tomllib

ROOT = pathlib.Path(__file__).resolve().parent.parent
TODAY = datetime.date.today()
MAX_EXCEPTION_DAYS = 180
SRC_DIRS = ("crates/seyal-core/src", "crates/seyal-term/src", "crates/seyal-client/src", "crates/seyal-protocol/src", "crates/seyal-browser/src")
TOOLS = {
    "cargo-deny": "cargo install cargo-deny --locked",
    "cargo-audit": "cargo install cargo-audit --locked",
    "gitleaks": "brew install gitleaks   (or https://github.com/gitleaks/gitleaks/releases)",
    "actionlint": "brew install actionlint   (or go install github.com/rhysd/actionlint/cmd/actionlint@latest)",
}
CRATES_IO = "https://github.com/rust-lang/crates.io-index"


# ---------------------------------------------------------------- workflows

USES = re.compile(r"^\s*-?\s*uses:\s*(\S+)(.*)$")
PINNED = re.compile(r"^[\w.-]+/[\w./-]+@[0-9a-f]{40}$")
CARGO = re.compile(r"\bcargo\s+(?:\+\S+\s+)?(build|check|clippy|test|run|install|tree|metadata|doc|bench|fetch)\b")


GOOD_PAGES_WF = """name: pages
on:
  workflow_call:
jobs:
  deploy:
    runs-on: ubuntu-latest
    permissions:
      contents: read
    steps:
      - name: Upload to Cloudflare Pages
        uses: cloudflare/wrangler-action@953926a2e2182532811c01a25e53647d93bf07c0 # v4.1.3
        with:
          apiToken: ${{ secrets.CLOUDFLARE_API_TOKEN }}
"""


def indent(line):
    return len(line) - len(line.lstrip())


def check_workflow(name, text):
    """Return a list of problems in one workflow file (line-based: the files are simple on purpose)."""
    bad = []
    lines = text.splitlines()
    code = [l.split(" #")[0] if not l.lstrip().startswith("#") else "" for l in lines]
    if re.search(r"\bpull_request_target\b", "\n".join(code), re.M):
        bad.append(f"{name}: pull_request_target runs untrusted code with secrets; use pull_request")
    in_jobs, jobs = False, {}
    for i, l in enumerate(code):
        if re.match(r"^jobs:\s*$", l):
            in_jobs = True
        elif in_jobs and re.match(r"^  [\"']?[\w-]+[\"']?:\s*$", l):
            jobs[l.strip()[:-1].strip("\"'")] = i
        elif in_jobs and l.strip() and indent(l) == 0:
            in_jobs = False
    ends = list(jobs.values())[1:] + [len(lines)]
    publish_lines = range(0)
    deploy_lines = range(0)
    report_lines = range(0)
    sign_lines = range(0)
    test_sign_lines = range(0)
    attest_lines = range(0)
    trigger_keys = []
    if "on:" in code:
        for line in code[code.index("on:") + 1:]:
            if line.strip() and indent(line) == 0:
                break
            if line.strip() and indent(line) == 2:
                trigger_keys.append(line)
    manual_only = trigger_keys == ["  workflow_dispatch:"]
    # This test shares protected signing credentials, but only on a manual
    # default-branch run. Never extend the allowance to PR or schedule triggers.
    test_manual = False
    if name == "macos-signing-test.yml" and "on:" in code:
        trigger_lines = []
        for line in code[code.index("on:") + 1:]:
            if line.strip() and indent(line) == 0:
                break
            if line.strip():
                trigger_lines.append(line)
        test_manual = trigger_lines == ["  workflow_dispatch:"]
    for (job, start), end in zip(jobs.items(), ends):
        block = code[start:end]
        if not any(re.match(r"^    permissions:", l) for l in block):
            bad.append(f"{name}: job '{job}' declares no permissions (least privilege: contents: read)")
        if name == "release.yml" and job == "build":
            sign_lines = range(start, end)
        if name == "release.yml" and job == "publish":
            publish_lines = range(start, end)
        if test_manual and job == "sign-test" and (
            "    if: github.ref == format('refs/heads/{0}', github.event.repository.default_branch)" in block
            and "    environment: macos-signing" in block
            and "    runs-on: macos-15" in block
        ):
            test_sign_lines = range(start, end)
        if test_manual and test_sign_lines and job == "publish-test" and (
            "    needs: sign-test" in block and "    environment: release" in block
            and "    runs-on: ubuntu-latest" in block
            and "    if: github.ref == format('refs/heads/{0}', github.event.repository.default_branch) && needs.sign-test.result == 'success'" in block
        ):
            publish_lines = range(start, end)
        # Artifact attestations use short-lived GitHub OIDC only in a dedicated
        # manual default-branch Ubuntu job, with no Apple or publish credentials.
        release_attest = (name == "release.yml" and job == "attest"
                          and "    needs: build" in block
                          and "    if: github.ref == format('refs/heads/{0}', github.event.repository.default_branch) && inputs.channel != 'alpha'" in block)
        fixture_attest = (name == "release-attestation-test.yml" and job == "attest-test"
                          and "    if: github.ref == format('refs/heads/{0}', github.event.repository.default_branch)" in block)
        if (manual_only and (release_attest or fixture_attest)
            and "    runs-on: ubuntu-latest" in block
            and "      contents: read" in block):
            attest_lines = range(start, end)
        if name == "pages.yml" and job == "deploy":
            deploy_lines = range(start, end)
        if name == "ci-macos.yml" and job == "report":
            report_lines = range(start, end)
    for i, l in enumerate(code):
        if re.match(r"^\s*-\s*\{", l) or re.match(r"^\s*permissions:\s*\{", l):
            bad.append(f"{name}:{i + 1}: flow-style step or permissions are not checked; use block style: {l.strip()}")
        pm = re.match(r"^(\s*)permissions:\s*(\S*)\s*$", l)
        if pm and pm.group(2) and pm.group(2) not in ("{}",):
            bad.append(f"{name}:{i + 1}: blanket or inline permissions: {l.strip()}")
        elif pm:
            for k in range(i + 1, len(code)):
                if code[k].strip() and indent(code[k]) <= len(pm.group(1)):
                    break
                if k in publish_lines and len(pm.group(1)) == 4 and code[k] == "      contents: write":
                    continue
                if k in attest_lines and len(pm.group(1)) == 4 and code[k] in (
                    "      attestations: write", "      id-token: write"
                ):
                    continue
                # The issue about failing macOS tests on main needs this one scope, only in ci-macos.yml's report job.
                if k in report_lines and len(pm.group(1)) == 4 and code[k] == "      issues: write":
                    continue
                if re.match(r"^\s*[\w-]+:\s*(?!read\b|none\b)\S", code[k]):
                    bad.append(f"{name}:{k + 1}: only read or none permissions allowed: {code[k].strip()}")
        # Issue #182's release-only tap update has one narrowly scoped cross-repository token.
        # Keep every other custom secret rejected besides the Cloudflare Pages upload binding below.
        tap_secret = (
            name == "release.yml"
            and l.strip() == "GH_TOKEN: ${{ secrets.HOMEBREW_TAP_TOKEN }}"
        )
        pages_secret = (
            i in deploy_lines and i - 2 in deploy_lines
            and l == "          apiToken: ${{ secrets.CLOUDFLARE_API_TOKEN }}"
            and code[i - 1] == "        with:"
            and re.fullmatch(r"        uses: cloudflare/wrangler-action@[0-9a-f]{40}", code[i - 2])
        )
        # Only the protected macOS signing step may receive Apple credentials.
        apple_secret = (
            ((name == "release.yml" and i in sign_lines) or i in test_sign_lines)
            and l in (
                "          APPLE_CERTIFICATE_P12_BASE64: ${{ secrets.APPLE_CERTIFICATE_P12_BASE64 }}",
                "          APPLE_CERTIFICATE_PASSWORD: ${{ secrets.APPLE_CERTIFICATE_PASSWORD }}",
                "          APPLE_APP_SPECIFIC_PASSWORD: ${{ secrets.APPLE_APP_SPECIFIC_PASSWORD }}",
            )
            and any(code[k] == ("      - name: Test signing, notarization, stapling and Gatekeeper"
                                if i in test_sign_lines else "      - name: Sign, notarize and verify Seyal")
                    for k in range(i - 1, max((test_sign_lines if i in test_sign_lines else sign_lines).start - 1,
                                              i - 12), -1))
        )
        if re.search(r"\bsecrets\b(?!\.GITHUB_TOKEN\b)", l) and not (tap_secret or pages_secret or apple_secret):
            bad.append(f"{name}:{i + 1}: secrets other than GITHUB_TOKEN; this repository's CI needs none: {l.strip()}")
        m = USES.match(lines[i]) if not lines[i].lstrip().startswith("#") else None
        if m and not m.group(1).startswith("./"):
            if not PINNED.match(m.group(1)):
                bad.append(f"{name}:{i + 1}: action not pinned to a full commit SHA: {m.group(1)}")
            elif not re.match(r"^\s*#\s*v?\d", m.group(2)):
                bad.append(f"{name}:{i + 1}: pinned action needs a '# vX.Y.Z' comment naming the reviewed release")
            if m.group(1).startswith("actions/checkout@"):
                step = indent(lines[i]) - (2 if lines[i].lstrip().startswith("-") else 0)
                j = i + 1
                while j < len(lines) and not (lines[j].strip() and indent(lines[j]) <= step):
                    j += 1
                if not any(re.search(r"persist-credentials:\s*false", x) for x in lines[max(0, i - 2):j]):
                    bad.append(f"{name}:{i + 1}: actions/checkout must set persist-credentials: false")
        if CARGO.search(l) and "--locked" not in l and "--offline" not in l:
            bad.append(f"{name}:{i + 1}: cargo without --locked: {l.strip()}")
    return bad


def static_workflows():
    files = sorted((ROOT / ".github/workflows").glob("*.y*ml"))
    bad = [] if files else ["no workflow files found"]
    actions = sorted((ROOT / ".github/actions").rglob("action.y*ml"))
    for f in files:
        bad += check_workflow(f.name, f.read_text())
    for f in actions:
        bad += check_workflow(str(f.relative_to(ROOT)), f.read_text())
    return bad


# ------------------------------------------------------------------- unsafe

RUST_TOKEN = re.compile(
    r"/\*.*?\*/|//[^\n]*|(?<![\w])b?r(#*)\".*?\"\1|b?\"(?:\\.|[^\"\\])*\"|b?'(?:\\.[^']*|[^\\'])'", re.S)


def strip_rust(text):
    """Blank comments, strings and char literals (keeping newlines) so `unsafe` in prose is ignored."""
    return RUST_TOKEN.sub(lambda m: "\n" * m.group().count("\n"), text)


AUTO_TRAITS = ("Send", "Sync", "Unpin", "UnwindSafe", "RefUnwindSafe")


def check_unsafe(root, allowlist, impl_ok=None):
    """Unsafe is allowed only as documented blocks in listed files (docs/rust-standards.md, Unsafe).
    `impl_ok` maps a file to the one type for which `unsafe impl <Protocol> for <Type>` is also
    allowed there (an Objective-C protocol conformance declared with objc2's `define_class!` has no
    other spelling). `unsafe impl` of Send, Sync and the other auto traits is never allowed."""
    impl_ok = impl_ok or {}
    bad, seen = [], set()
    for d in SRC_DIRS:
        for f in sorted((root / d).rglob("*.rs")):
            rel = f.relative_to(root).as_posix()
            code = strip_rust(f.read_text())
            for m in re.finditer(r"\bunsafe\b\s*(\w*)", code):
                line = code.count("\n", 0, m.start()) + 1
                if m.group(1) == "impl" and rel in impl_ok:
                    seen.add(rel)
                    head = code[m.start():code.find("\n", m.start())]
                    conf = re.match(r"unsafe\s+impl\s+(\w+)\s+for\s+(\w+)\b", head)
                    if not conf or conf.group(2) != impl_ok[rel] or conf.group(1) in AUTO_TRAITS:
                        bad.append(f"{rel}:{line}: 'unsafe impl' is allowed here only as `unsafe impl <Protocol> for {impl_ok[rel]}` (never an auto trait)")
                elif m.group(1) in ("fn", "impl", "trait", "extern"):
                    bad.append(f"{rel}:{line}: 'unsafe {m.group(1)}' is outside the unsafe boundary (blocks only)")
                else:
                    seen.add(rel)
                    if rel not in allowlist:
                        bad.append(f"{rel}:{line}: unsafe in a file not in scripts/unsafe-allowlist.txt (FFI files only; needs review)")
            if re.search(r'\bextern\s+"', code):
                bad.append(f"{rel}: extern block outside the unsafe boundary")
    bad += [f"scripts/unsafe-allowlist.txt: {p} has no unsafe left; remove it" for p in sorted(allowlist - seen)]
    return sorted(set(bad))


def static_unsafe():
    lines = (ROOT / "scripts/unsafe-allowlist.txt").read_text().splitlines()
    entries = [l.split() for l in lines if l.strip() and not l.startswith("#")]
    impls = {e[0]: e[1][len("+impl:"):] for e in entries if e[1:] and e[1].startswith("+impl:")}
    return check_unsafe(ROOT, {e[0] for e in entries}, impls)


# --------------------------------------------------------------- exceptions

def declared_exceptions(deny):
    """Every relaxation present in deny.toml, as (kind, id)."""
    out = set()
    for a in deny.get("advisories", {}).get("ignore", []):
        out.add(("advisory", a["id"] if isinstance(a, dict) else a))
    for e in deny.get("licenses", {}).get("exceptions", []):
        out.add(("license", e["crate"]))
    for b in deny.get("bans", {}).get("skip", []) + deny.get("bans", {}).get("allow", []):
        out.add(("ban", b["crate"] if isinstance(b, dict) else b))
    src = deny.get("sources", {})
    for g in src.get("allow-git", []):
        out.add(("source", g))
    for r in src.get("allow-registry", []):
        if r != CRATES_IO:
            out.add(("source", r))
    return out


POLICY = {  # table -> {key: required value, or None when the key may hold any list}
    "graph": {"all-features": True},
    "advisories": {"unmaintained": "all", "unsound": "all", "yanked": "deny", "ignore": None},
    "licenses": {"allow": None, "exceptions": None},
    "bans": {"multiple-versions": None, "wildcards": "deny", "allow-wildcard-paths": True, "skip": None, "allow": None},
    "sources": {"unknown-registry": "deny", "unknown-git": "deny", "allow-registry": None, "allow-git": None},
}
COPYLEFT = ("GPL", "AGPL", "LGPL", "SSPL", "BUSL", "CC-BY-NC")


def check_policy(deny):
    """deny.toml may only use the keys above, with the strict values; anything else is a silent relaxation."""
    bad = [f"deny.toml: table [{t}] is not part of the reviewed policy" for t in deny if t not in POLICY]
    for table, keys in POLICY.items():
        for k, v in deny.get(table, {}).items():
            if k not in keys:
                bad.append(f"deny.toml: [{table}] {k} is not allowed (unreviewed relaxation)")
            elif keys[k] is not None and v != keys[k]:
                bad.append(f"deny.toml: [{table}] {k} must be {keys[k]!r}, found {v!r}")
        for k, want in keys.items():
            if want is not None and k not in deny.get(table, {}):
                bad.append(f"deny.toml: [{table}] {k} must be set to {want!r}")
    for lic in deny.get("licenses", {}).get("allow", []):
        if any(c in lic for c in COPYLEFT):
            bad.append(f"deny.toml: copyleft licence allowed: {lic}")
    return bad


def check_exceptions(deny, ledger, today=TODAY):
    bad = check_policy(deny)
    listed = set()
    for n, e in enumerate(ledger.get("exception", []), 1):
        who = f"exception #{n} ({e.get('kind')}:{e.get('id')})"
        miss = [k for k in ("kind", "id", "rationale", "owner", "expires") if not str(e.get(k, "")).strip()]
        if miss:
            bad.append(f"{who}: missing {', '.join(miss)}")
            continue
        if e["kind"] not in ("advisory", "license", "ban", "source"):
            bad.append(f"{who}: unknown kind")
        if "*" in e["id"]:
            bad.append(f"{who}: wildcard ids are blanket ignores")
        exp = e["expires"]
        if not isinstance(exp, datetime.date):
            bad.append(f"{who}: expires must be a TOML date (YYYY-MM-DD)")
            continue
        if exp < today:
            bad.append(f"{who}: EXPIRED on {exp}; fix the dependency or renew with a new rationale")
        elif (exp - today).days > MAX_EXCEPTION_DAYS:
            bad.append(f"{who}: expires {exp}, more than {MAX_EXCEPTION_DAYS} days away")
        listed.add((e["kind"], e["id"]))
    declared = declared_exceptions(deny)
    for k, i in sorted(declared - listed):
        bad.append(f"deny.toml relaxes {k} {i} without a dated entry in scripts/supply-chain-exceptions.toml")
    for k, i in sorted(listed - declared):
        bad.append(f"exception {k} {i} matches nothing in deny.toml; remove it")
    return bad


def static_exceptions():
    deny = tomllib.loads((ROOT / "deny.toml").read_text())
    ledger = tomllib.loads((ROOT / "scripts/supply-chain-exceptions.toml").read_text())
    return check_exceptions(deny, ledger)


# -------------------------------------------------------------------- tools

def run(cmd, cwd=ROOT, env=None):
    p = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True)
    return p.returncode, p.stdout + p.stderr


def missing_tools(audit=True):
    return [
        f"{tool} not found. Install: {command}"
        for tool, command in TOOLS.items()
        if (audit or tool != "cargo-audit") and not shutil.which(tool)
    ]


def gitleaks_history(cwd=ROOT):
    """The secret scan over history. It must have scanned something: outside a git checkout (an
    exported tree, a copy) gitleaks logs "not a git repository", scans 0 commits and still exits
    0, which would pass the gate with nothing looked at."""
    # Only history reachable from the checked-out commit: the gate judges what is being merged.
    # Without --log-opts gitleaks scans every ref CI fetched, so a secret-looking string on any
    # other pushed branch would fail every PR and main.
    rc, out = run(["gitleaks", "git", "--no-banner", "--redact", "--log-opts=HEAD"], cwd=cwd)
    plain = re.sub(r"\x1b\[[0-9;]*m", "", out)
    m = re.search(r"(\d+) commits? scanned", plain)
    scanned = int(m.group(1)) if m else 0
    if rc == 0 and scanned == 0:
        return 1, ("gitleaks scanned 0 commits (not a git checkout, or no history): the secret scan "
                   "covered nothing. Run from a clone with history.\n"
                   + plain.strip()[-400:])
    return rc, out


def tool_gates(audit=True):
    bad = missing_tools(audit)
    if bad:
        return bad
    gates = [
        ("cargo deny (advisories, licenses, bans, sources)", ["cargo", "deny", "--locked", "--all-features", "check"]),
        ("cargo audit (RustSec, workspace lock)", ["cargo", "audit"]),
        ("cargo audit (seyal-core standalone lock)", ["cargo", "audit", "-f", "crates/seyal-core/Cargo.lock"]),
        ("gitleaks (history)", None),
        ("actionlint", ["actionlint"]),
    ]
    if not audit:  # CI keeps cargo audit (informational) in its own non-blocking job
        gates = [g for g in gates if "cargo audit" not in g[0]]
    bad = []
    for name, cmd in gates:
        rc, out = gitleaks_history() if cmd is None else run(cmd)
        print(f"  {'ok  ' if rc == 0 else 'FAIL'} {name}")
        if rc:
            bad.append(f"{name} failed:\n{out.strip()[-2500:]}")
    return bad


# -------------------------------------------------------------- self-test

GOOD_WF = """name: t
on: [pull_request]
jobs:
  a:
    runs-on: ubuntu-latest
    permissions:
      contents: read
    steps:
      - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0
        with:
          persist-credentials: false
      - run: cargo test --locked
"""


def expect(label, problems, needle, results):
    ok = any(needle in p for p in problems)
    results.append((label, ok, "" if ok else f"expected a problem containing {needle!r}, got {problems}"))


def fixture_crate(base, name, lic, deps=""):
    d = base / name
    (d / "src").mkdir(parents=True)
    (d / "src/lib.rs").write_text("")
    lic_line = f'license = "{lic}"\n' if lic else ""
    (d / "Cargo.toml").write_text(f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\npublish = false\n{lic_line}\n[dependencies]\n{deps}')
    return d


def git(cwd, *a):
    env = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@t", GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@t")
    subprocess.run(["git", *a], cwd=cwd, env=env, check=True, capture_output=True)


def deny_fixtures(results, tmp):
    deny_toml = (ROOT / "deny.toml").read_text()
    # Advisory database with one advisory against `libc` (a registry crate of this workspace; RustSec
    # ignores path crates), served from a local git repository, so no network is involved.
    db = tmp / "db"
    (db / "crates/libc").mkdir(parents=True)
    (db / "crates/libc/RUSTSEC-2024-0001.md").write_text(
        '```toml\n[advisory]\nid = "RUSTSEC-2024-0001"\npackage = "libc"\ndate = "2024-01-01"\n'
        'url = "https://example.invalid"\ncategories = ["denial-of-service"]\n[versions]\npatched = []\n```\n\n# Fixture\n\nFixture advisory.\n')
    git(db, "init", "-q", "-b", "main"); git(db, "add", "."); git(db, "commit", "-qm", "db")
    cfg = tmp / "deny.toml"
    cfg.write_text(deny_toml.replace("[advisories]\n", f'[advisories]\ndb-path = "{tmp / "dbclone"}"\ndb-urls = ["https://advisories.fixture.test/db"]\n', 1))

    gitcfg = tmp / "gitconfig"  # the fixture URL resolves to the local repository, so nothing is fetched
    gitcfg.write_text(f'[url "file://{db}"]\n\tinsteadOf = https://advisories.fixture.test/db\n')
    env = dict(os.environ, GIT_CONFIG_GLOBAL=str(gitcfg), GIT_CONFIG_NOSYSTEM="1")

    def check(project, which):
        return run(["cargo", "deny", "--locked", "--manifest-path", str(project / "Cargo.toml"), "--config", str(cfg), "check", which], env=env)

    ok = fixture_crate(tmp, "okdep", "MIT")
    gpl = fixture_crate(tmp, "gpldep", "GPL-3.0-only")
    gitrepo = fixture_crate(tmp, "gitdep", "MIT")
    git(gitrepo, "init", "-q", "-b", "main"); git(gitrepo, "add", "."); git(gitrepo, "commit", "-qm", "c")
    for label, dep, gate, needle in [
        ("clean dependency passes all gates", 'okdep = { path = "../okdep" }', "all", None),
        ("prohibited licence (GPL) fails licenses", 'gpldep = { path = "../gpldep" }', "licenses", "error[rejected]"),
        ("git source fails sources", f'gitdep = {{ git = "file://{gitrepo}" }}', "sources", "source-not-allowed"),
    ]:
        proj = fixture_crate(tmp, "proj" + str(abs(hash(label)) % 10**6), "MIT", dep + "\n")
        subprocess.run(["cargo", "generate-lockfile", "--manifest-path", str(proj / "Cargo.toml")], capture_output=True)
        rc, out = check(proj, gate)
        if needle is None:
            results.append((label, rc == 0, out[-600:] if rc else ""))
        else:
            results.append((label, rc != 0 and needle in out, f"rc={rc}\n{out[-800:]}" if not (rc != 0 and needle in out) else ""))
    rc, out = run(["cargo", "deny", "--locked", "--manifest-path", str(ROOT / "Cargo.toml"), "--config", str(cfg), "check", "advisories"], env=env)
    results.append(("known advisory fails advisories", rc != 0 and "RUSTSEC-2024-0001" in out, f"rc={rc}\n{out[-800:]}" if not (rc != 0 and "RUSTSEC-2024-0001" in out) else ""))
    # scripts/licenses.py shares the licence policy at the cargo-metadata level.
    for label, dep, want in [("licenses.py accepts permissive", "okdep", 0), ("licenses.py rejects copyleft", "gpldep", 1)]:
        proj = fixture_crate(tmp, "lic" + dep, "MIT", f'{dep} = {{ path = "../{dep}" }}\n')
        rc, out = run([sys.executable, "-I", str(ROOT / "scripts/licenses.py"), str(proj)])
        results.append((label, rc == want, out[-400:] if rc != want else ""))


def gitleaks_history_fixtures(results, tmp):
    """The history gate must fail when nothing was scanned (SEC recheck NEW-4)."""
    bare = tmp / "nogit"
    bare.mkdir()
    (bare / "f.txt").write_text("x\n")
    rc, out = gitleaks_history(bare)
    results.append(("gitleaks history gate fails outside a git checkout", rc != 0 and "scanned 0 commits" in out, out[-300:] if rc == 0 else ""))
    repo = tmp / "withgit"
    repo.mkdir()
    (repo / "f.txt").write_text("x\n")
    env = {**os.environ, "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t", "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t", "GIT_CONFIG_GLOBAL": "/dev/null"}
    for c in (["git", "init", "-q"], ["git", "add", "-A"], ["git", "commit", "-q", "-m", "1"]):
        run(c, cwd=repo, env=env)
    rc, out = gitleaks_history(repo)
    results.append(("gitleaks history gate passes a clean repository", rc == 0, out[-300:] if rc else ""))
    # A token on another branch is not part of this history; on this branch it is.
    for c in (["git", "checkout", "-q", "-b", "other"],):
        run(c, cwd=repo, env=env)
    # Built at run time so this file never contains a token-shaped string itself.
    token = "ghp_" + "".join(secrets.choice("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789") for _ in range(36))
    (repo / "config.env").write_text("GITHUB_TOKEN=" + token + "\n")
    for c in (["git", "add", "-A"], ["git", "commit", "-q", "-m", "token"], ["git", "checkout", "-q", "-"]):
        run(c, cwd=repo, env=env)
    rc, out = gitleaks_history(repo)
    results.append(("gitleaks history gate ignores a token that only another branch holds", rc == 0, out[-300:] if rc else ""))
    run(["git", "merge", "-q", "other"], cwd=repo, env=env)
    rc, out = gitleaks_history(repo)
    results.append(("gitleaks history gate fails a token in the checked-out history", rc != 0 and "leaks found" in out, out[-300:] if rc == 0 else ""))


def gitleaks_fixtures(results, tmp):
    d = tmp / "leak"
    d.mkdir()
    (d / "clean.txt").write_text("nothing to see\n")
    rc, out = run(["gitleaks", "dir", "--no-banner", "--redact", str(d)])
    results.append(("gitleaks accepts a clean tree", rc == 0, out[-400:] if rc else ""))
    # Built at run time so this file never contains a token-shaped string itself.
    (d / "config.env").write_text("GITHUB_TOKEN=" + "ghp_" + "".join(secrets.choice("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789") for _ in range(36)) + "\n")
    rc, out = run(["gitleaks", "dir", "--no-banner", "--redact", str(d)])
    results.append(("gitleaks rejects a committed token", rc != 0 and "leaks found" in out, out[-400:] if rc == 0 else ""))


def self_test():
    results = []
    # workflows
    results.append(("good workflow passes", check_workflow("good.yml", GOOD_WF) == [], str(check_workflow("good.yml", GOOD_WF))))
    results.append(("repository workflows pass", static_workflows() == [], str(static_workflows())))
    for label, mutate, needle in [
        ("tag-pinned action rejected", lambda t: t.replace("@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0", "@v4"), "not pinned"),
        ("branch-pinned action rejected", lambda t: t.replace("@11d5960a326750d5838078e36cf38b85af677262 # v4.4.0", "@main"), "not pinned"),
        ("pinned action without version comment rejected", lambda t: t.replace(" # v4.4.0", ""), "comment"),
        ("job without permissions rejected", lambda t: t.replace("    permissions:\n      contents: read\n", ""), "no permissions"),
        ("write permission rejected", lambda t: t.replace("contents: read", "contents: write"), "write"),
        ("write-all rejected", lambda t: t.replace("    permissions:\n      contents: read\n", "    permissions: write-all\n"), "blanket"),
        ("pull_request_target rejected", lambda t: t.replace("[pull_request]", "[pull_request_target]"), "pull_request_target"),
        ("custom secret rejected", lambda t: t + "      - run: echo ${{ secrets.DEPLOY_KEY }}\n", "secrets other than"),
        ("checkout without persist-credentials:false rejected", lambda t: t.replace("        with:\n          persist-credentials: false\n", ""), "persist-credentials"),
        ("flow-style step rejected", lambda t: t + "      - { uses: actions/checkout@v4 }\n", "flow-style"),
        ("flow-style permissions rejected", lambda t: t.replace("    permissions:\n      contents: read\n", "    permissions: { contents: write }\n"), "flow-style"),
        ("write scope far below permissions rejected", lambda t: t.replace("      contents: read\n", "      contents: read\n" + "      # pad\n" * 9 + "      issues: write\n"), "issues: write"),
        ("secrets['X'] rejected", lambda t: t + "      - run: echo ${{ secrets['X'] }}\n", "secrets"),
        ("toJSON(secrets) rejected", lambda t: t + "      - run: echo ${{ toJSON(secrets) }}\n", "secrets"),
        ("cargo +nightly without --locked rejected", lambda t: t.replace("cargo test --locked", "cargo +nightly test"), "--locked"),
        ("quoted job key still needs permissions", lambda t: t.replace("  a:\n    runs-on: ubuntu-latest\n    permissions:\n      contents: read\n", "  \"a\":\n    runs-on: ubuntu-latest\n"), "no permissions"),
        ("cargo without --locked rejected", lambda t: t.replace("cargo test --locked", "cargo test"), "--locked"),
    ]:
        expect(label, check_workflow("bad.yml", mutate(GOOD_WF)), needle, results)
    results.append(("Cloudflare token only on the Pages upload action", check_workflow("pages.yml", GOOD_PAGES_WF) == [], str(check_workflow("pages.yml", GOOD_PAGES_WF))))
    for label, name, mutate, needle in [
        ("Cloudflare token in another workflow rejected", "other.yml", lambda t: t, "secrets other than"),
        ("Cloudflare token in another job rejected", "pages.yml", lambda t: t.replace("  deploy:", "  build:"), "secrets other than"),
        ("Cloudflare token on another action rejected", "pages.yml", lambda t: t.replace("cloudflare/wrangler-action", "another/action"), "secrets other than"),
        ("Cloudflare token in a run step rejected", "pages.yml", lambda t: t + "      - run: echo ${{ secrets.CLOUDFLARE_API_TOKEN }}\n", "secrets other than"),
        ("GitHub Pages write scope rejected", "pages.yml", lambda t: t.replace("contents: read", "pages: write"), "only read or none"),
        ("OIDC write scope rejected", "pages.yml", lambda t: t.replace("contents: read", "id-token: write"), "only read or none"),
    ]:
        expect(label, check_workflow(name, mutate(GOOD_PAGES_WF)), needle, results)
    # the macOS report job may hold issues: write, and nothing else, nowhere else
    report_wf = GOOD_WF.replace("  a:\n", "  report:\n").replace("      contents: read\n", "      contents: read\n      issues: write\n")
    results.append(("macOS report job with issues: write passes", check_workflow("ci-macos.yml", report_wf) == [], str(check_workflow("ci-macos.yml", report_wf))))
    for label, name, text in [
        ("issues: write outside ci-macos.yml rejected", "ci.yml", report_wf),
        ("issues: write in another job rejected", "ci-macos.yml", report_wf.replace("  report:\n", "  test:\n")),
        ("another write scope in the report job rejected", "ci-macos.yml", report_wf.replace("contents: read", "contents: write")),
    ]:
        expect(label, check_workflow(name, text), "only read or none", results)
    # Signing diagnostics may use exactly the protected Apple bindings in a manual
    # default-branch macOS job, and contents: write only in the dependent draft job.
    signing_test_wf = """name: macOS signing test
on:
  workflow_dispatch:
jobs:
  sign-test:
    if: github.ref == format('refs/heads/{0}', github.event.repository.default_branch)
    runs-on: macos-15
    environment: macos-signing
    permissions:
      contents: read
    steps:
      - name: Test signing, notarization, stapling and Gatekeeper
        env:
          APPLE_CERTIFICATE_P12_BASE64: ${{ secrets.APPLE_CERTIFICATE_P12_BASE64 }}
          APPLE_CERTIFICATE_PASSWORD: ${{ secrets.APPLE_CERTIFICATE_PASSWORD }}
          APPLE_APP_SPECIFIC_PASSWORD: ${{ secrets.APPLE_APP_SPECIFIC_PASSWORD }}
        run: bash scripts/sign-notarize-macos.sh
  publish-test:
    if: github.ref == format('refs/heads/{0}', github.event.repository.default_branch) && needs.sign-test.result == 'success'
    needs: sign-test
    runs-on: ubuntu-latest
    environment: release
    permissions:
      contents: write
    steps:
      - run: echo draft
"""
    results.append(("protected manual signing test passes",
                    check_workflow("macos-signing-test.yml", signing_test_wf) == [], ""))
    for label, name, mutate, needle in [
        ("test Apple secret in another workflow rejected", "other.yml", lambda t: t, "secrets other than"),
        ("test with PR trigger rejected", "macos-signing-test.yml",
         lambda t: t.replace("  workflow_dispatch:", "  workflow_dispatch:\n  pull_request:"), "secrets other than"),
        ("test without default-branch guard rejected", "macos-signing-test.yml",
         lambda t: t.replace("    if: github.ref", "    # if: github.ref"), "secrets other than"),
        ("test without signing environment rejected", "macos-signing-test.yml",
         lambda t: t.replace("environment: macos-signing", "environment: other"), "secrets other than"),
        ("test with extra secret rejected", "macos-signing-test.yml",
         lambda t: t.replace("APPLE_CERTIFICATE_PASSWORD: ${{ secrets.APPLE_CERTIFICATE_PASSWORD }}",
                             "GH_TOKEN: ${{ secrets.HOMEBREW_TAP_TOKEN }}"), "secrets other than"),
        ("test publish without release environment rejected", "macos-signing-test.yml",
         lambda t: t.replace("environment: release", "environment: other"), "only read or none"),
        ("test publish without signing dependency rejected", "macos-signing-test.yml",
         lambda t: t.replace("needs: sign-test", "needs: other"), "only read or none"),
        ("test publish without success guard rejected", "macos-signing-test.yml",
         lambda t: t.replace(" && needs.sign-test.result == 'success'", ""), "only read or none"),
        ("test signing write scope rejected", "macos-signing-test.yml",
         lambda t: t.replace("contents: read", "contents: write"), "only read or none"),
    ]:
        expect(label, check_workflow(name, mutate(signing_test_wf)), needle, results)
    attest_fixture = """name: release proof
on:
  workflow_dispatch:
jobs:
  attest-test:
    if: github.ref == format('refs/heads/{0}', github.event.repository.default_branch)
    runs-on: ubuntu-latest
    permissions:
      contents: read
      id-token: write
      attestations: write
    steps:
      - run: echo fixture
"""
    results.append(("isolated manual attestation fixture passes",
                    check_workflow("release-attestation-test.yml", attest_fixture) == [], ""))
    for label, name, candidate in [
        ("attestation outside approved workflow rejected", "ci.yml", attest_fixture),
        ("attestation with push trigger rejected", "release-attestation-test.yml",
         attest_fixture.replace("  workflow_dispatch:", "  workflow_dispatch:\n  push:")),
        ("attestation without default branch guard rejected", "release-attestation-test.yml",
         attest_fixture.replace("    if: github.ref", "    # if: github.ref")),
        ("attestation with macOS runner rejected", "release-attestation-test.yml",
         attest_fixture.replace("ubuntu-latest", "macos-15")),
        ("attestation cannot access publication scope", "release-attestation-test.yml",
         attest_fixture.replace("contents: read", "contents: write")),
    ]:
        expect(label, check_workflow(name, candidate), "only read or none", results)
    # unsafe boundary
    with tempfile.TemporaryDirectory() as t:
        t = pathlib.Path(t)
        for d in SRC_DIRS:
            (t / d).mkdir(parents=True)
        src = t / "crates/seyal-core/src/ffi.rs"
        src.write_text('// unsafe in a comment is fine\nfn f() { let _ = "unsafe"; \n // SAFETY: no preconditions.\n unsafe { libc::getpid() }; }\n')
        results.append(("documented unsafe block in allowed file passes", check_unsafe(t, {"crates/seyal-core/src/ffi.rs"}) == [], str(check_unsafe(t, {"crates/seyal-core/src/ffi.rs"}))))
        expect("unsafe in an unlisted file rejected", check_unsafe(t, set()), "not in scripts/unsafe-allowlist.txt", results)
        expect("stale allowlist entry rejected", check_unsafe(t, {"crates/seyal-core/src/ffi.rs", "crates/seyal-core/src/gone.rs"}), "gone.rs has no unsafe", results)
        src.write_text("unsafe fn g() {}\n")
        expect("unsafe fn rejected", check_unsafe(t, {"crates/seyal-core/src/ffi.rs"}), "unsafe fn", results)
        src.write_text("unsafe impl Send for X {}\n")
        expect("unsafe impl rejected", check_unsafe(t, {"crates/seyal-core/src/ffi.rs"}), "unsafe impl", results)
        allow_sink = {"crates/seyal-core/src/ffi.rs": "Sink"}
        src.write_text("unsafe impl SCStreamOutput for Sink {}\n")
        results.append(("protocol impl for the named type passes", check_unsafe(t, {"crates/seyal-core/src/ffi.rs"}, allow_sink) == [], str(check_unsafe(t, {"crates/seyal-core/src/ffi.rs"}, allow_sink))))
        expect("the same impl in a file without the marker fails", check_unsafe(t, {"crates/seyal-core/src/ffi.rs"}), "unsafe impl", results)
        src.write_text("unsafe impl Send for Sink {}\n")
        expect("unsafe impl Send fails even where the marker applies", check_unsafe(t, {"crates/seyal-core/src/ffi.rs"}, allow_sink), "never an auto trait", results)
        src.write_text("unsafe impl Proto for Other {}\n")
        expect("unsafe impl for another type fails", check_unsafe(t, {"crates/seyal-core/src/ffi.rs"}, allow_sink), "only as", results)
        src.write_text("unsafe fn g() {}\n")
        expect("unsafe fn still rejected where the marker applies", check_unsafe(t, {"crates/seyal-core/src/ffi.rs"}, allow_sink), "unsafe fn", results)
        src.write_text("fn f() {}\n")
        for crate in ("seyal-client", "seyal-protocol"):
            (t / "crates" / crate / "src/x.rs").write_text("fn f() {\n // SAFETY: none.\n unsafe { libc::getuid() };\n}\n")
            expect(f"unsafe in an unlisted {crate} file rejected", check_unsafe(t, set()), f"crates/{crate}/src/x.rs", results)
            (t / "crates" / crate / "src/x.rs").unlink()
    # exception ledger
    exp = lambda d: datetime.date.today() + datetime.timedelta(days=d)
    ok = {"kind": "advisory", "id": "RUSTSEC-2000-0001", "rationale": "r", "owner": "o", "expires": exp(30)}
    def with_deny(extra):  # the reviewed policy plus one relaxation
        d = tomllib.loads((ROOT / "deny.toml").read_text())
        d["advisories"]["ignore"] = []
        d.setdefault("sources", {})["allow-git"] = []  # likewise: fixtures add their own
        for t, v in extra.items():
            d.setdefault(t, {}).update(v)
        return d
    deny = with_deny({"advisories": {"ignore": ["RUSTSEC-2000-0001"]}})
    empty = with_deny({})
    results.append(("scoped dated exception passes", check_exceptions(deny, {"exception": [ok]}) == [], str(check_exceptions(deny, {"exception": [ok]}))))
    results.append(("empty ledger and no ignores pass", check_exceptions(empty, {}) == [], ""))
    expect("expired exception rejected", check_exceptions(deny, {"exception": [dict(ok, expires=exp(-1))]}), "EXPIRED", results)
    expect("far-future exception rejected", check_exceptions(deny, {"exception": [dict(ok, expires=exp(400))]}), "days away", results)
    expect("exception without owner rejected", check_exceptions(deny, {"exception": [dict(ok, owner="")]}), "missing owner", results)
    expect("ignore without ledger entry rejected", check_exceptions(deny, {}), "without a dated entry", results)
    expect("ledger entry matching nothing rejected", check_exceptions(empty, {"exception": [ok]}), "matches nothing", results)
    expect("wildcard exception rejected", check_exceptions(deny, {"exception": [dict(ok, id="RUSTSEC-*")]}), "wildcard", results)
    expect("licence exception without ledger rejected", check_exceptions(with_deny({"licenses": {"exceptions": [{"crate": "x", "allow": ["GPL-3.0"]}]}}), {}), "license x", results)
    for label, mut, needle in [
        ("unmaintained = workspace rejected", {"advisories": {"unmaintained": "workspace", "unsound": "all", "yanked": "deny"}}, "unmaintained must be"),
        ("unknown-git = warn rejected", {"sources": {"unknown-git": "warn"}}, "unknown-git must be"),
        ("sources.allow-org rejected", {"sources": {"allow-org": {"github": ["x"]}}}, "allow-org is not allowed"),
        ("bans.skip-tree rejected", {"bans": {"skip-tree": [{"crate": "x"}]}}, "skip-tree is not allowed"),
        ("licenses.clarify rejected", {"licenses": {"clarify": [{"crate": "x"}]}}, "clarify is not allowed"),
        ("graph.exclude rejected", {"graph": {"exclude": ["x"]}}, "exclude is not allowed"),
        ("copyleft allow rejected", {"licenses": {"allow": ["GPL-3.0-only"]}}, "copyleft"),
    ]:
        base = tomllib.loads((ROOT / "deny.toml").read_text())
        for t, v in mut.items():
            base.setdefault(t, {}).update(v)
        expect(label, check_policy(base), needle, results)
    results.append(("repository deny.toml policy passes", check_policy(tomllib.loads((ROOT / "deny.toml").read_text())) == [], ""))
    expect("extra source rejected without ledger", check_exceptions(with_deny({"sources": {"allow-git": ["https://example.invalid/r"]}}), {}), "source https", results)
    # tool-backed fixtures
    miss = missing_tools(audit=False)
    if miss:
        results.append(("tool fixtures", False, "\n".join(miss)))
    else:
        with tempfile.TemporaryDirectory() as t:
            t = pathlib.Path(t)
            (t / "deny").mkdir()
            deny_fixtures(results, t / "deny")
            (t / "gl").mkdir()
            gitleaks_fixtures(results, t / "gl")
            (t / "glh").mkdir()
            gitleaks_history_fixtures(results, t / "glh")
        with tempfile.TemporaryDirectory() as t:
            wf = pathlib.Path(t) / ".github/workflows"
            wf.mkdir(parents=True)
            (wf / "bad.yml").write_text(GOOD_WF.replace("      - run: cargo test --locked", "      - run: echo ${{ github.nope }}"))
            rc, out = run(["actionlint", str(wf / "bad.yml")])
            results.append(("actionlint rejects a malformed expression", rc != 0, out[-300:] if rc == 0 else ""))
    failed = 0
    for label, ok_, detail in results:
        print(f"  {'ok  ' if ok_ else 'FAIL'} {label}")
        if not ok_:
            failed += 1
            print("       " + detail.replace("\n", "\n       "))
    print(f"self-test: {len(results) - failed}/{len(results)} fixtures behaved as expected")
    return [f"{failed} self-test fixture(s) failed"] if failed else []


# --------------------------------------------------------------------- main

def report(title, problems):
    print(f"{'ok  ' if not problems else 'FAIL'} {title}")
    for p in problems:
        print("     " + p.replace("\n", "\n     "))
    return bool(problems)


def main(argv):
    mode = argv[1] if len(argv) > 1 else "all"
    audit = "--skip-audit" not in argv
    if mode not in ("static", "tools", "self-test", "all"):
        print(__doc__)
        return 2
    failed = False
    if mode in ("static", "all"):
        failed |= report("workflows: SHA-pinned actions, scoped permissions, --locked", static_workflows())
        failed |= report("unsafe boundary (scripts/unsafe-allowlist.txt)", static_unsafe())
        failed |= report("exception ledger (dated, scoped, matched)", static_exceptions())
    if mode in ("tools", "all"):
        print("tool gates:")
        failed |= report("tool gates", tool_gates(audit))
    if mode in ("self-test", "all"):
        print("self-test:")
        failed |= report("self-test", self_test())
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
