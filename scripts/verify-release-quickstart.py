#!/usr/bin/env python3
"""Verify the customer quick start and release-specific documentation claims against one
released Seyal artifact (issues #154 and #159).

It never installs, uninstalls or modifies anything outside a throwaway directory:
- the app runs with a private HOME, so state, config and the socket are isolated;
- the terminal content is synthetic (`/bin/sh`, a generated Git fixture);
- the checks pass unknown launch flags only when --expect-top-level-cli identifies an
  artifact with the new argument handling. Older builds open a window on those flags.

Usage:
  verify-release-quickstart.py --release 0.0.1-beta.6 --app /path/Seyal.app [--zip FILE --sha256 HEX]
                               [--docs website/src/content/docs] [--ui] [--window]
                               [--expect-top-level-cli] [--report out.json]
  verify-release-quickstart.py --release 0.0.1-beta.6 --docs-only [--sha256 HEX] [--docs website/src/content/docs]
  verify-release-quickstart.py --release 0.0.1-beta.6 --self-test --sha256 HEX

Modes:
  default      headless: runs `seyal-term --service` and drives it with `--ctl`.
  --window     also opens the real window, ends it and reopens it (needs a display and a GPU).
  --ui         also replays scripted key chords through the offscreen scene runner (needs a GPU).
  --docs-only  only the static documentation checks; needs no app.

Exit status is 0 only when no check failed. Skipped checks are listed, never counted as passes.
"""

from __future__ import annotations

import argparse
import contextlib
import hashlib
import io
import json
import os
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from collections.abc import Callable, Iterator
from functools import partial
from pathlib import Path
from urllib.parse import urlsplit

RESULTS: list[dict] = []
# A documentation name on a line carrying one of these markers (case-insensitive) is deliberately not in the release.
UNRELEASED_MARKERS = ("⏭", "not in release", "not in 20")
# Commands without JSON arguments that are safe to replay in the isolated profile.
SAFE_CTL = re.compile(
    r"^seyal --ctl (actions\.list|session\.list|config path|config check|core\.health|settings\.list|keys\.list|help)\s*$"
)


PARAMETERIZED_GUIDES = {
    "settings.list": "agents/configuration.md",
    "market.install": "configure/marketplace.md",
    "update.latest": "help/updates.md",
    "settings.reset": "configure/customize.md",
}


def record(name: str, status: str, detail: str = "") -> None:
    RESULTS.append({"check": name, "status": status, "detail": detail})
    print(f"{status:5} {name}" + (f" - {detail}" if detail else ""), flush=True)


def check(name: str, ok: bool, detail: str = "") -> bool:
    record(name, "PASS" if ok else "FAIL", detail)
    return ok


def skip(name: str, why: str) -> None:
    record(name, "SKIP", why)


# ---------------------------------------------------------------- static documentation checks


def doc_files(docs: Path) -> list[Path]:
    return sorted(docs.rglob("*.md"))


def static_checks(release: str, docs: Path, sha256: str | None) -> None:
    files = doc_files(docs)
    check("docs: sources found", bool(files), f"{len(files)} pages under {docs}")
    stale: list[str] = []
    # Pages may name a beta tag as an example, so SemVer numbers count only when a beta is under test.
    number = r"20\d\d\.\d\d\.\d\d" + (r"|\d+\.\d+\.\d+-beta\.\d+" if "-beta." in release else "")
    for path in files:
        for line_no, line in enumerate(path.read_text().splitlines(), 1):
            for found in re.findall(rf"(?<![\w.])v?({number})(?!\w|\.\d)", line):
                if found != release:
                    stale.append(f"{path.relative_to(docs)}:{line_no} {found}")
    check("docs: every release number is the release under test", not stale, "; ".join(stale[:5]))

    install = (docs / "start/install.md").read_text()
    if sha256:
        check("docs: install page shows the artifact SHA-256", sha256.lower() in install.lower())
    else:
        skip("docs: install page shows the artifact SHA-256", "no --sha256 given")
    check(
        "docs: install page says checksum is not provenance",
        "not notarization or provenance" in install and "#verify-public-release-evidence" in install,
    )
    check(
        "docs: install page gives no launch-protection bypass",
        not re.search(r"open anyway|xattr|quarantine|spctl --master-disable|right-click.*open", install, re.I),
    )

    public = docs.parent.parent.parent / "public"
    missing = []
    for path in files:
        for ref in re.findall(r"!\[[^\]]*\]\((/images/[^)\s]+)\)", path.read_text()):
            if not (public / ref.lstrip("/")).exists():
                missing.append(f"{path.relative_to(docs)} -> {ref}")
    check("docs: every referenced image exists", not missing, "; ".join(missing))
    stale_images = sorted(p for p in (public / "images").rglob("*.png") if release.replace(".", "-") not in str(p)
                          and "blog" not in p.relative_to(public).parts)  # posts keep their own pictures
    check(
        "docs: images live under this release's folder",
        not stale_images,
        ", ".join(str(p.relative_to(public)) for p in stale_images),
    )

    pages = {str(p.relative_to(docs).with_suffix("")) for p in files}
    bad_links = []
    for path in files:
        for target in re.findall(r"\]\((/[^)#\s]*)", path.read_text()):
            if target.startswith(("/images/", "/raw/")):
                continue
            slug = target.strip("/")
            if slug and slug not in pages and slug + "/index" not in pages and slug != "":
                bad_links.append(f"{path.relative_to(docs)} -> {target}")
    check("docs: internal page links resolve to a source page", not bad_links, "; ".join(bad_links[:5]))

    commands = doc_commands(docs)
    for action in PARAMETERIZED_GUIDES:
        name = f"docs: fenced {action} example"
        try:
            guide_params(commands, action)
            check(name, True)
        except ValueError as exc:
            check(name, False, str(exc))


def claims_in_docs(docs: Path) -> tuple[str, str] | None:
    """The release number and archive digest the customer pages state."""
    try:
        status = (docs / "help/release-status.md").read_text()
        install = (docs / "start/install.md").read_text()
    except OSError:
        return None
    release = re.search(r"covers release \*\*(\d{4}\.\d\d\.\d\d|\d+\.\d+\.\d+(?:-beta\.\d+)?)\*\*", status)
    digest = re.search(r"\b[0-9a-f]{64}\b", install)
    return (release.group(1), digest.group(0)) if release and digest else None


def marked_unreleased(line: str) -> bool:
    lower = line.lower()
    return any(marker in lower for marker in UNRELEASED_MARKERS)


def names_in_docs(docs: Path) -> dict[str, list[str]]:
    """Dotted action/setting names in code spans, excluding lines marked as not in the release."""
    found: dict[str, list[str]] = {}
    for path in doc_files(docs):
        for line in path.read_text().splitlines():
            if marked_unreleased(line):
                continue
            for name in re.findall(r"`([a-z_]+(?:\.[a-z_0-9]+)+)`", line):
                if name.startswith(("params.", "result.")) or name == "service.log":
                    continue
                found.setdefault(name, []).append(str(path.relative_to(docs)))
    return found


def fenced_commands(text: str) -> Iterator[tuple[int, str]]:
    in_block = False
    for index, line in enumerate(text.splitlines()):
        line = line.strip()
        if line.startswith("```"):
            in_block = not in_block
        elif in_block and not marked_unreleased(line) and line.split(maxsplit=1)[:1] == ["seyal"]:
            yield index, line


def doc_commands(docs: Path) -> list[tuple[str, str]]:
    pages = ("start/install.md", "start/quick-start.md", "help/troubleshooting.md",
             "configure/configuration.md", *PARAMETERIZED_GUIDES.values())
    return [(page, command) for page in pages
            for _, command in fenced_commands((docs / page).read_text())]


def guide_example(commands: list[tuple[str, str]], action: str) -> tuple[str, dict]:
    page = PARAMETERIZED_GUIDES[action]
    prefix = ["seyal", "--ctl", action]
    matches = [command for source, command in commands
               if source == page and command.split(maxsplit=3)[:3] == prefix]
    if len(matches) != 1:
        raise ValueError(f"{page}: expected one {action} example, found {len(matches)}")
    argv = shlex.split(matches[0])
    if len(argv) != 4:
        raise ValueError(f"{page}: {action} must take one JSON object")
    params = json.loads(argv[3])
    if not isinstance(params, dict):
        raise ValueError(f"{page}: {action} must take one JSON object")
    return matches[0], params


def guide_params(commands: list[tuple[str, str]], action: str) -> dict:
    page = PARAMETERIZED_GUIDES[action]
    _, params = guide_example(commands, action)
    if action == "settings.list" and (
        params.keys() != {"query"} or not isinstance(params["query"], str) or not params["query"].strip()
    ):
        raise ValueError(f"{page}: settings.list must supply only a nonempty query")
    if action == "update.latest":
        source = params.get("source")
        if params.keys() != {"source"} or not isinstance(source, str):
            raise ValueError(f"{page}: update.latest must supply only a source URL")
        url = urlsplit(source)
        if not source.startswith("https://") or not url.hostname or any(c.isspace() for c in source):
            raise ValueError(f"{page}: update.latest must use an HTTPS source")
        if "\\" in url.netloc:
            raise ValueError(f"{page}: update.latest has an invalid HTTPS authority")
        # urlsplit validates the port lazily. Check it before rewriting the scheme.
        try:
            _ = url.port
        except ValueError as exc:
            raise ValueError(f"{page}: update.latest has an invalid HTTPS port") from exc
    if action == "settings.reset" and (
        params.keys() != {"all", "confirm"} or params["all"] is not True or params["confirm"] is not True
    ):
        raise ValueError(f"{page}: bulk reset must pass all:true and confirm:true with no other options")
    if action == "market.install" and params != {"name": "example"}:
        raise ValueError(f"{page}: market.install must pass exactly the example name")
    return params


# ---------------------------------------------------------------- isolated runtime


class Sandbox:
    def __init__(self, app: Path, keep: bool) -> None:
        self.bin = str(app / "Contents/MacOS/seyal-term")
        self.keep = keep
        base = Path(tempfile.gettempdir())
        probe = base / "sq-xxxxxx/Library/Application Support/seyal-beta/core.sock.lock"
        if len(str(probe)) > 100:  # the Unix socket path limit is 104 bytes
            base = Path("/tmp")
        self.home = Path(tempfile.mkdtemp(prefix="sq-", dir=base))
        self.procs: list[subprocess.Popen] = []
        # An allowlist, not a filter: the app also reads XDG_* and SEYAL_* settings that would point it
        # at the user's real service, state or configuration.
        self.env = {"HOME": str(self.home), "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "LANG": "en_US.UTF-8", "TERM": "xterm-256color"}
        self.git_env = {**self.env, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}

    def ctl(self, *args: str, timeout: float = 20) -> subprocess.CompletedProcess:
        return subprocess.run(
            [self.bin, "--ctl", *args], env=self.env, capture_output=True, text=True, timeout=timeout
        )

    def call(self, action: str, params: dict | None = None):
        done = self.ctl(action, json.dumps(params or {}))
        if done.returncode != 0:
            raise RuntimeError(f"{action} failed: {done.stdout.strip()} {done.stderr.strip()}")
        return json.loads(done.stdout) if done.stdout.strip().startswith(("{", "[")) else done.stdout

    def start(self, window: bool, reuse: bool = False) -> subprocess.Popen:
        argv = [self.bin] if window else [self.bin, "--service"]
        if not reuse and self.ctl("core.info", timeout=5).returncode == 0:
            raise RuntimeError("a service already answers in the sandbox profile; refusing to use it")
        with open(self.home / ("window.log" if window else "service.log"), "ab") as log:
            proc = subprocess.Popen(argv, env=self.env, stdout=log, stderr=log, start_new_session=True)
        self.procs.append(proc)
        deadline = time.time() + 20
        while time.time() < deadline:
            if self.ctl("core.info", timeout=5).returncode == 0:
                return proc
            time.sleep(0.05)
        raise RuntimeError("the service did not answer within 20 s")

    def read(self, session: str) -> str:
        return self.call("session.read", {"session": session})["text"]

    def wait_for(self, session: str, text: str, timeout: float = 15) -> bool:
        deadline = time.time() + timeout
        while time.time() < deadline:
            if text in self.read(session):
                return True
            time.sleep(0.05)
        return False

    def stop_all(self) -> None:
        try:
            subprocess.run([self.bin, "--stop-all"], env=self.env, capture_output=True, timeout=30)
            deadline = time.time() + 10
            while time.time() < deadline and self.ctl("core.info", timeout=5).returncode == 0:
                time.sleep(0.1)
        except (OSError, subprocess.SubprocessError):
            pass  # nothing to stop (the binary is missing or hung); the process groups are ended below
        for proc in self.procs:
            if proc.poll() is None:
                try:
                    os.killpg(proc.pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass

    def cleanup(self) -> None:
        try:
            self.stop_all()
        finally:
            if not self.keep and self.home.exists() and str(self.home).startswith(("/tmp/sq-", tempfile.gettempdir())):
                shutil.rmtree(self.home, ignore_errors=True)


def make_fixture(root: Path, env: dict) -> Path:
    """A tiny synthetic Git project; the committer identity is fixed and fake."""
    project = root / "shop-api"
    (project / "src").mkdir(parents=True)
    (project / "src/cart.py").write_text("def total(items):\n    return sum(i['price'] for i in items)\n")
    git = ["git", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "-c", "core.hooksPath=/dev/null",
           "-c", "commit.gpgsign=false"]
    run = dict(cwd=project, check=True, env=env)
    subprocess.run([*git, "init", "-q", "-b", "main"], **run)
    subprocess.run([*git, "add", "-A"], **run)
    subprocess.run([*git, "commit", "-q", "-m", "Add cart total"], **run)
    (project / "src/cart.py").write_text("def total(items):\n    return round(sum(i['price'] * i.get('qty', 1) for i in items), 2)\n")
    return project


# ---------------------------------------------------------------- artifact and runtime checks


def artifact_checks(release: str, app: Path, zip_path: Path | None, sha256: str | None) -> None:
    if zip_path and sha256:
        digest = hashlib.sha256(zip_path.read_bytes()).hexdigest()
        check("artifact: archive SHA-256 matches the expected value", digest == sha256.lower(), digest)
    else:
        skip("artifact: archive SHA-256", "pass --zip and --sha256")
    plist = subprocess.run(
        ["/usr/bin/defaults", "read", str(app / "Contents/Info"), "CFBundleShortVersionString"],
        capture_output=True, text=True,
    )
    # Apple bundle versions are numeric, so a beta's bundle carries no suffix (scripts/bundle-mac.sh).
    check("artifact: bundle version is the release under test", plist.stdout.strip() == release.split("-")[0],
          plist.stdout.strip())
    sig = subprocess.run(["/usr/bin/codesign", "-dv", str(app)], capture_output=True, text=True)
    adhoc = "Signature=adhoc" in sig.stderr
    record("artifact: signing state (informational, not a trust claim)", "INFO",
           "ad-hoc signature, no TeamIdentifier" if adhoc else "a non-ad-hoc signature is present; update the docs")
    assess = subprocess.run(["/usr/sbin/spctl", "-a", "-vv", str(app)], capture_output=True, text=True)
    record("artifact: Gatekeeper assessment (informational)", "INFO", (assess.stderr or assess.stdout).strip().splitlines()[0])


def top_level_cli_checks(box: Sandbox, release: str) -> None:
    def launch(flag: str) -> subprocess.CompletedProcess:
        return subprocess.run([box.bin, flag], env=box.env, capture_output=True, text=True, timeout=10)

    version = launch("--version")
    check("app CLI: --version prints the tagged release", version.returncode == 0
          and version.stdout.strip() == f"seyal {release}", version.stdout.strip())
    help_result = launch("--help")
    modes = ("--service", "--ctl", "--mcp", "--stop-all", "--snapshot", "--window-size")
    check("app CLI: --help lists the launch modes", help_result.returncode == 0
          and all(mode in help_result.stdout for mode in modes))
    unknown = launch("--unknown-launch-option-for-verification")
    check("app CLI: unrecognized flags exit 2 and point to help",
          unknown.returncode == 2 and "--help" in unknown.stderr and not unknown.stdout,
          unknown.stderr.strip())
    check("app CLI: informational and invalid arguments leave the service stopped",
          box.ctl("core.info", timeout=5).returncode == 3)


def runtime_checks(box: Sandbox, release: str, docs: Path | None, window: bool) -> None:
    t0 = time.time()
    box.start(window)
    project = make_fixture(box.home, box.git_env)
    if window:
        deadline = time.time() + 20
        sessions: list = []
        while time.time() < deadline and not sessions:
            sessions = box.call("session.list")
            time.sleep(0.05)
        session = sessions[0]["session"]
    else:
        ws = box.call("workspace.create", {"name": "quickstart", "cwd": str(project)})["workspace"]
        tab = box.call("tab.create", {"workspace": ws, "name": "dev", "cwd": str(project), "argv": ["/bin/sh"]})
        session = tab["session"]
    box.call("session.send_text", {"session": session, "text": "PS1='$ '; printf 'Seyal is ready\\n'\n"})
    ok = box.wait_for(session, "\nSeyal is ready\n")
    elapsed = time.time() - t0
    check(f"quick start 1: first shell and first command output ({'window' if window else 'service'} mode)", ok, f"{elapsed:.2f}s")

    layout = box.call("layout.get")["model"]
    panes = layout["panes"]
    check("quick start 1: the shell is visible in the layout", len(panes) >= 1, f"{len(panes)} pane(s)")
    first_pane = panes[0]["id"]
    box.call("pane.split", {"pane": first_pane, "dir": "right", "cwd": str(project)})
    check("quick start 2: split right creates a second pane",
          len(box.call("layout.get")["model"]["panes"]) == len(panes) + 1)
    new = box.call("pane.split", {"pane": first_pane, "dir": "down", "cwd": str(project)})
    second = new["session"]
    box.call("session.send_text", {"session": second, "text": "pwd\n"})
    check("quick start 2: a new pane is its own shell in the project folder",
          box.wait_for(second, "shop-api"), "pwd output names the fixture folder")

    box.call("session.send_text", {"session": session, "text": "export SEYAL_QUICKSTART=ready\n"})
    if window:
        proc = box.procs[0]
        os.killpg(proc.pid, signal.SIGKILL)  # the window dies; its service must keep running
        time.sleep(1)
        alive = box.ctl("core.info", timeout=5).returncode == 0
        check("quick start 4: the service keeps running after the window process ends", alive)
        box.start(True, reuse=True)  # the window attaches to the service that kept running
    else:
        skip("quick start 4: close the window and return to the same shell", "needs --window (no window in headless mode)")
    box.call("session.send_text", {"session": session, "text": "printf '%s\\n' \"$SEYAL_QUICKSTART\"\n"})
    if window:
        check("quick start 4: the variable survived closing the window", box.wait_for(session, "\nready\n"))

    # Service restart: the layout returns with fresh shells (documented in session state).
    before = [(w["name"], [t["name"] for t in w["tabs"]]) for w in box.call("layout.get")["model"]["workspaces"]]
    box.stop_all()
    time.sleep(1)
    box.procs.clear()
    box.start(False)
    after = [(w["name"], [t["name"] for t in w["tabs"]]) for w in box.call("layout.get")["model"]["workspaces"]]
    check("session state: layout returns after the service restarts", before == after, f"{after}")
    restored = box.call("session.list")
    check("session state: restored sessions are marked as restored, with fresh shells",
          bool(restored) and all(s.get("origin") == "restored" for s in restored))

    # Documented CLI behaviour.
    helped = box.ctl("help")
    check("cli: `seyal --ctl help` lists actions", helped.returncode == 0 and "actions.list" in helped.stdout)
    versioned = box.ctl("--version")
    check("cli: `--ctl --version` prints the CLI package version, not the release",
          versioned.returncode == 0 and versioned.stdout.startswith("seyalctl ") and release not in versioned.stdout,
          versioned.stdout.strip())
    unknown = box.ctl("no.such.action")
    check("cli: an unknown action fails with a message and a non-zero status",
          unknown.returncode != 0 and (unknown.stdout + unknown.stderr).strip() != "")
    cfg = box.ctl("config", "check")
    check("config: a fresh profile has no file and every default applies",
          cfg.returncode == 0 and "no config file" in cfg.stdout)

    if docs:
        actions = {a["name"]: a for a in box.call("actions.list")}
        settings = {s["key"] for s in box.call("settings.list")}
        known = actions.keys() | settings
        missing = {n: p for n, p in names_in_docs(docs).items() if n not in known}
        check("docs: every action and setting named in the docs exists in the release",
              not missing, "; ".join(f"{n} ({p[0]})" for n, p in sorted(missing.items())[:8]))
        failed = []
        ran = 0
        commands = doc_commands(docs)
        for page, command in commands:
            if not SAFE_CTL.match(command):
                continue
            argv = command.split()[2:]
            done = box.ctl(*argv)
            ran += 1
            if done.returncode != 0:
                failed.append(f"{page}: {command} -> rc {done.returncode}")
        check("docs: every replayable documented command succeeds", not failed and ran > 0, f"{ran} run; " + "; ".join(failed))
        parameterized_guide_checks(box, commands, actions, settings)
        worktree_guide_checks(box)
        ssh_guide_checks(box)
        agent_guide_checks(box)
        update_guide_checks(box, commands)
        settings_reset_guide_checks(box, commands)


def parameterized_guide_checks(box: Sandbox, commands: list[tuple[str, str]],
                               actions: dict[str, dict], settings: set[str]) -> None:
    name = "guide: settings.list runs the documented query"
    try:
        params = guide_params(commands, "settings.list")
        rows = box.call("settings.list", params)
        check(name, isinstance(rows, list) and 0 < len(rows) < len(settings))
    except (ValueError, RuntimeError, OSError, subprocess.SubprocessError) as exc:
        check(name, False, str(exc))

    name = "guide: market.install arguments match the release schema"
    try:
        params = guide_params(commands, "market.install")
        # actions.list exposes the argument types enforced before action dispatch.
        args = actions["market.install"]["args"]
        required = {arg["name"] for arg in args if arg["required"]}
        check(name, required <= params.keys()
              and any(arg["name"] == "name" and arg["type"] == "string" for arg in args))
    except (ValueError, KeyError, TypeError) as exc:
        check(name, False, str(exc))


def update_guide_checks(box: Sandbox, commands: list[tuple[str, str]]) -> None:
    """Exercise the update source argument without fetching from an external server."""
    # A supplied HTTP URL reaches the source validator, which rejects it before any request.
    # Deny network access even if ignoring the argument regresses to the built-in HTTPS endpoint.
    name = "guide: update.latest uses the supplied source and rejects HTTP"
    try:
        params = guide_params(commands, "update.latest")
        params["source"] = urlsplit(params["source"])._replace(scheme="http").geturl()
        done = subprocess.run(
            ["/usr/bin/sandbox-exec", "-p", "(version 1)(allow default)(deny network*)",
             box.bin, "--ctl", "update.latest", json.dumps(params)],
            env=box.env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=20,
        )
        error = json.loads(done.stdout or "{}").get("error", {})
    except (OSError, subprocess.SubprocessError, ValueError) as exc:
        check(name, False, str(exc))
        return
    check(name,
          done.returncode == 2 and error.get("code") == "update_check_failed"
          and error.get("message") == "update.release_source must be an https address",
          done.stderr.strip())


def settings_reset_guide_checks(box: Sandbox, commands: list[tuple[str, str]]) -> None:
    """Replay the bulk reset last, since it resets the shared settings of this fixture."""
    try:
        params = guide_params(commands, "settings.reset")
    except ValueError as exc:
        check("guide: the bulk reset example has valid arguments", False, str(exc))
        return
    config = Path(box.call("config.path")["path"]).resolve()
    if not config.parent.is_relative_to(box.home.resolve()):
        raise RuntimeError("refusing to edit a settings-reset fixture outside the sandbox profile")
    contents = b'version = 1\n\n[term]\ncursor_style = "bar"\n'
    config.parent.mkdir(parents=True, exist_ok=True)
    with config.open("xb") as fixture:
        fixture.write(contents)

    def file_setting_applied() -> bool:
        origin = box.call("config.origin", {"key": "term.cursor_style"})
        return origin["value"] == "bar" and origin["origin"]["from"] == "config"

    check("guide: the bulk reset fixture loads an active TOML preference",
          box.call("config.reload")["applied"] and file_setting_applied())
    font = {"key": "term.font_size"}
    cursor = {"key": "term.cursor_blink"}
    font_default = box.call("settings.get", font)["default"]
    cursor_default = box.call("settings.get", cursor)["default"]
    font_override = 16 if font_default != 16 else 17
    box.call("settings.set", {**font, "value": font_override})
    box.call("settings.set", {**cursor, "value": not cursor_default})

    unconfirmed = {key: value for key, value in params.items() if key != "confirm"}
    refused = box.ctl("settings.reset", json.dumps(unconfirmed))
    check("guide: bulk settings reset requires confirmation",
          refused.returncode != 0 and "confirmation_required" in refused.stdout + refused.stderr
          and box.call("settings.get", font)["value"] == font_override
          and box.call("settings.get", cursor)["value"] == (not cursor_default))
    box.call("settings.reset", params)
    check("guide: confirmed bulk reset restores shared defaults",
          box.call("settings.get", font)["value"] == font_default
          and box.call("settings.get", cursor)["value"] == cursor_default)
    check("guide: confirmed bulk reset preserves an active TOML preference",
          config.is_file() and config.read_bytes() == contents
          and box.call("config.reload")["applied"] and file_setting_applied())


def worktree_guide_checks(box: Sandbox) -> None:
    """Replays terminal/test-in-a-worktree.md on a synthetic repository."""
    repo = box.home / "guide-repo"
    repo.mkdir()
    git = ["git", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false"]
    (repo / "test.sh").write_text('#!/bin/sh\necho "running 3 checks"\necho "ok 1\nok 2\nok 3"\n')
    (repo / "test.sh").chmod(0o755)
    subprocess.run([*git, "init", "-q", "-b", "main"], cwd=repo, check=True, env=box.git_env)
    subprocess.run([*git, "add", "-A"], cwd=repo, check=True, env=box.git_env)
    subprocess.run([*git, "commit", "-q", "-m", "first commit"], cwd=repo, check=True, env=box.git_env)
    try:
        made = box.call("worktree.create", {"repo": str(repo), "name": "fix-login"})
        check("guide: worktree.create makes seyal/<name> inside the repository",
              made.get("branch") == "seyal/fix-login" and made.get("path", "").endswith("worktrees/fix-login"))
        listed = box.call("worktree.list", {"repo": str(repo)})["worktrees"]
        check("guide: worktree.list shows the base checkout and the new one",
              any(w.get("is_base") for w in listed) and len(listed) == 2)
        cwd = made["path"]

        def run_job() -> dict:
            job = box.call("job.start", {"argv": ["./test.sh"], "cwd": cwd})["job"]
            done = box.call("job.wait", {"job": job, "timeout_ms": 10000})
            return {"done": done, "text": box.call("job.output", {"job": job}).get("text", "")}

        ok = run_job()
        check("guide: a passing job exits 0 and prints the documented lines",
              ok["done"].get("exit") == 0 and "running 3 checks" in ok["text"] and "ok 3" in ok["text"])
        (Path(cwd) / "test.sh").write_text('#!/bin/sh\necho "FAIL 2"\nexit 1\n')
        bad = run_job()
        check("guide: a failing job exits 1 and shows its output",
              bad["done"].get("exit") == 1 and "FAIL 2" in bad["text"])
        refused = box.ctl("worktree.remove", json.dumps({"repo": str(repo), "name": "fix-login"}))
        check("guide: removal refuses a checkout with uncommitted changes",
              refused.returncode != 0 and "uncommitted" in refused.stdout + refused.stderr)
        subprocess.run([*git, "commit", "-q", "-am", "work"], cwd=cwd, check=True, env=box.git_env)
        refused = box.ctl("worktree.remove", json.dumps({"repo": str(repo), "name": "fix-login"}))
        check("guide: removal refuses commits beyond the baseline until forced",
              refused.returncode != 0 and "beyond its baseline" in refused.stdout + refused.stderr)
        gone = box.call("worktree.remove", {"repo": str(repo), "name": "fix-login", "force": True})
        branches = subprocess.run(["git", "branch", "--list", "seyal/fix-login"], cwd=repo, capture_output=True, text=True, env=box.git_env).stdout
        check("guide: forced removal deletes the checkout but keeps the branch and its commit",
              gone.get("branch_kept") is True and not Path(cwd).exists() and "seyal/fix-login" in branches)
    except (RuntimeError, KeyError, OSError, subprocess.SubprocessError) as error:
        check("guide: the worktree walkthrough runs", False, str(error)[:200])


def ssh_guide_checks(box: Sandbox) -> None:
    """Replays the saved-host steps of terminal/connecting-machines.md.

    Only an unreachable loopback port is used, so nothing can connect or be trusted. The system ssh
    still reads the real ~/.ssh/config and known_hosts (it ignores $HOME for those); this check only
    reads them and writes nothing. The unknown-key refusal and the trusted-host path were run by hand
    against a loopback sshd with the owner's approval (recorded in the pull request), not by this script.
    """
    try:
        added = box.call("host.add", {"label": "Test box", "host": "127.0.0.1", "user": "fixture", "port": 9})
        check("guide: host.add saves a host and connects to nothing",
              added.get("host_id") == "h1" and added.get("state") == "disconnected")
        listed = box.call("host.list")
        check("guide: host.list shows the saved host without network access",
              "h1" in json.dumps(listed))
        refused = box.ctl("host.connect", json.dumps({"host_id": "h1"}))
        check("guide: connecting to an unreachable or untrusted host fails explicitly, nothing is trusted",
              refused.returncode != 0 and bool((refused.stdout + refused.stderr).strip()))
        box.call("host.remove", {"host_id": "h1"})
    except (RuntimeError, KeyError, OSError, subprocess.SubprocessError) as error:
        check("guide: the saved-host walkthrough runs", False, str(error)[:200])


def agent_guide_checks(box: Sandbox) -> None:
    """Replays agents/side-by-side.md with a fixture agent (a shell script, not a provider)."""
    script = box.home / "fake-agent.sh"
    script.write_text(
        "#!/bin/sh\nseq=0\n"
        "report() { seq=$((seq+1)); printf '{\"token\":\"%s\",\"seq\":%s,\"state\":\"%s\",\"message\":\"%s\"}\\n'"
        ' "$SEYAL_AGENT_TOKEN" "$seq" "$1" "$2" >> "$SEYAL_AGENT_REPORT"; }\n'
        'report working "writing the change"\nsleep 2\nreport blocked "needs your answer"\n'
        "printf 'Apply the change? [y/n] '\nread answer\n"
        "printf '\\033[2J\\033[H\\nApplied (%s)\\n' \"$answer\"\n"
        'report done "finished: $answer"\nsleep 60\n'
    )
    script.chmod(0o755)
    try:
        started = box.call("agent.start", {"name": "implement", "argv": [str(script)], "cwd": str(box.home)})
        session = started["session"]
        waited = box.call("agent.wait", {"agents": ["implement"], "until": ["blocked"], "timeout_ms": 15000})
        check("guide: a reporting agent reaches blocked and agent.wait returns", waited.get("satisfied") is True)
        box.call("session.send_text", {"session": session, "text": "y\n"})
        waited = box.call("agent.wait", {"agents": ["implement"], "until": ["done"], "timeout_ms": 15000})
        check("guide: after the answer and a cleared prompt the agent reaches done", waited.get("satisfied") is True)
        box.call("agent.start", {"name": "review", "argv": ["/bin/sleep", "30"], "cwd": str(box.home)})
        moved = box.call("agent.handover", {"from": "implement", "to": "review", "task": "Review the new tests"})
        check("guide: a handover is queued and excludes credentials",
              moved.get("delivery") in ("queued", "delivered") and "credentials" in moved.get("excluded", []))
        box.call("agent.attach", {"agent": "review", "holder": "me"})
        refused = box.ctl("agent.prompt", json.dumps({"agent": "review", "text": "hello"}))
        check("guide: automation is refused while a holder is attached",
              refused.returncode != 0 and "taken_over" in refused.stdout + refused.stderr)
        box.call("agent.release", {"agent": "review", "holder": "me"})
        for name in ("implement", "review"):
            box.ctl("agent.close", json.dumps({"agent": name}))
    except (RuntimeError, KeyError, OSError, subprocess.SubprocessError) as error:
        check("guide: the two-agent walkthrough runs", False, str(error)[:200])


def ui_checks(box: Sandbox, app: Path) -> None:
    """Scripted key chords through the release's own offscreen scene runner (needs a GPU)."""
    box.stop_all()  # a live window or service in this profile would clash with the scene runner
    time.sleep(1)
    scene = [
        {"key": "Cmd+D"}, {"wait_ms": 300}, {"assert_panes": 2},
        {"key": "Cmd+Shift+D"}, {"wait_ms": 300}, {"assert_panes": 3},
        {"key": "Cmd+T"}, {"wait_ms": 300}, {"assert_panes": 4},  # panes are counted across all tabs
        {"key": "Cmd+Shift+P"}, {"type": "text", "session": "focused", "text": "update"}, {"wait_ms": 300},
        {"snapshot": str(box.home / "palette.png")},
    ]
    script = box.home / "chords.json"
    script.write_text(json.dumps(scene))
    scene_env = dict(box.env, SEYAL_STATE_DIR=str(box.home / "scene-state"))  # never share the live service's state
    done = subprocess.run(
        [box.bin, "--snapshot", str(box.home / "out.png"), "--size", "1080x675", "--script", str(script)],
        env=scene_env, capture_output=True, text=True, timeout=120, cwd=box.home,
    )
    detail = (done.stderr.strip().splitlines() or [""])[-1]
    check("ui: Cmd+D, Cmd+Shift+D and Cmd+T change panes and tabs as documented", done.returncode == 0, detail)
    check("ui: the action palette opens on Cmd+Shift+P and renders (inspect the image for `update: check for updates`; use --keep)",
          (box.home / "palette.png").exists(), str(box.home / "palette.png"))


EXPECTED = {
    "a stale release number": "release number",
    "a stale release number with a v prefix": "release number",
    "a wrong checksum": "SHA-256",
    "a launch-protection bypass": "bypass",
    "a missing image": "image",
    "pagination in the release settings query": "fenced settings.list",
    "a misspelled update source": "fenced update.latest",
    "an invalid update source port": "fenced update.latest",
    "an invalid update source authority": "fenced update.latest",
    "a bulk reset without confirmation": "fenced settings.reset",
    "a numeric marketplace version": "fenced market.install",
}


def mutate_guide_example(text: str, action: str, change: Callable[[dict], dict]) -> str:
    commands = list(fenced_commands(text))
    page = PARAMETERIZED_GUIDES[action]
    command, params = guide_example([(page, line) for _, line in commands], action)
    replacement = shlex.join(["seyal", "--ctl", action, json.dumps(change(params))])
    index = next(index for index, line in commands if line == command)
    lines = text.splitlines(keepends=True)
    lines[index] = lines[index].replace(command, replacement, 1)
    return "".join(lines)


def invalid_update_port(params: dict) -> dict:
    url = urlsplit(params["source"])
    authority = re.sub(r":[0-9]*$", "", url.netloc)
    return {**params, "source": url._replace(netloc=f"{authority}:abc").geturl()}


def invalid_update_authority(params: dict) -> dict:
    return {**params, "source": params["source"].replace("example.com", "example.com\\releases", 1)}


def static_failures(docs: Path, release: str, sha256: str) -> list[str]:
    before = len(RESULTS)
    with contextlib.redirect_stdout(io.StringIO()):
        static_checks(release, docs, sha256)
    failures = [r["check"] for r in RESULTS[before:] if r["status"] == "FAIL"]
    del RESULTS[before:]
    return failures


def self_test(docs: Path, release: str, sha256: str) -> int:
    """Prove the static checks fail on broken documentation, using a throwaway copy."""
    work = Path(tempfile.mkdtemp(prefix="sq-self-"))
    try:
        site = work / "website"
        shutil.copytree(docs, site / "src/content/docs")
        shutil.copytree(docs.parent.parent.parent / "public", site / "public")
        copy = site / "src/content/docs"
        mutations = {
            "a stale release number": ("start/install.md", lambda s: s.replace(release, "2000.01.01", 1)),
            "a wrong checksum": ("start/install.md", lambda s: s.replace(sha256, "0" * 64)),
            "a launch-protection bypass": ("start/install.md", lambda s: s + "\nChoose Open Anyway.\n"),
            "a stale release number with a v prefix": ("start/install.md", lambda s: s.replace("v" + release, "v2000.01.01", 1) if "v" + release in s else s + "\nSee v2000.01.01.\n"),
            "a missing image": ("start/quick-start.md", lambda s: s + "\n![x](/images/missing.png)\n"),
        }
        argument_mutations = {
            "pagination in the release settings query": ("settings.list", lambda p: {**p, "limit": 3}),
            "a misspelled update source": ("update.latest", lambda p: {"sources": p["source"]}),
            "an invalid update source port": ("update.latest", invalid_update_port),
            "an invalid update source authority": ("update.latest", invalid_update_authority),
            "a bulk reset without confirmation": ("settings.reset", lambda p: {k: v for k, v in p.items() if k != "confirm"}),
            "a numeric marketplace version": ("market.install", lambda p: {**p, "version": 1}),
        }
        mutations.update({
            label: (PARAMETERIZED_GUIDES[action], partial(mutate_guide_example, action=action, change=change))
            for label, (action, change) in argument_mutations.items()
        })
        clean = not static_failures(copy, release, sha256)
        record("self-test: the unmodified pages pass", "PASS" if clean else "FAIL")
        if not clean:
            return 1
        # Exercise the fence filter with both examples present, including during the rejection tests.
        settings_guide = copy / PARAMETERIZED_GUIDES["settings.list"]
        settings_guide.write_text(
            settings_guide.read_text()
            + f"\n```sh\nseyal --ctl settings.list '{{\"query\":\"font\",\"limit\":3}}' # Not in release {release}\n```\n"
        )
        paired = not static_failures(copy, release, sha256)
        record("self-test: a marked development example can accompany the release example", "PASS" if paired else "FAIL")
        if not paired:
            return 1
        broken = 0
        for label, (page, change) in mutations.items():
            expect = EXPECTED[label]
            target = copy / page
            original = target.read_text()
            target.write_text(change(original))
            caught = any(expect in failure for failure in static_failures(copy, release, sha256))
            target.write_text(original)
            record(f"self-test: the checks reject {label}", "PASS" if caught else "FAIL")
            broken += not caught
        return 1 if broken else 0
    finally:
        shutil.rmtree(work, ignore_errors=True)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--release", help="release number, e.g. 0.0.1-beta.6")
    parser.add_argument("--from-docs", action="store_true",
                        help="take the release number and archive digest the pages claim (for the pull-request gate)")
    parser.add_argument("--app", type=Path, help="path to the unpacked Seyal app bundle")
    parser.add_argument("--zip", type=Path, help="the downloaded archive, for the checksum check")
    parser.add_argument("--sha256", help="the expected archive SHA-256")
    parser.add_argument("--docs", type=Path, default=Path("website/src/content/docs"))
    parser.add_argument("--docs-only", action="store_true")
    parser.add_argument("--self-test", action="store_true", help="prove the static checks fail on broken docs")
    parser.add_argument("--expect-top-level-cli", action="store_true",
                        help="replay seyal --help, --version and an invalid flag on an artifact with those commands")
    parser.add_argument("--window", action="store_true")
    parser.add_argument("--ui", action="store_true")
    parser.add_argument("--keep", action="store_true", help="keep the throwaway directory for inspection")
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    if args.from_docs:
        claimed = claims_in_docs(args.docs)
        if claimed is None:
            print("--from-docs: release-status.md must say 'This page covers release **X**' and install.md must show a SHA-256", file=sys.stderr)
            return 2
        args.release, args.sha256 = claimed
    if not args.release:
        parser.error("--release is required unless --from-docs is given")

    if args.self_test:
        if not args.sha256:
            print("--self-test needs --sha256", file=sys.stderr)
            return 2
        return self_test(args.docs, args.release, args.sha256)
    docs = args.docs if args.docs.is_dir() else None
    if docs is None:
        check("docs: directory exists", False, str(args.docs))
    else:
        static_checks(args.release, docs, args.sha256)
    if not args.docs_only:
        if sys.platform != "darwin" or not args.app:
            print("The runtime checks need macOS and --app; use --docs-only otherwise.", file=sys.stderr)
            return 2
        box = None
        try:
            artifact_checks(args.release, args.app, args.zip, args.sha256)
            box = Sandbox(args.app, args.keep)
            if args.expect_top_level_cli:
                top_level_cli_checks(box, args.release)
            else:
                skip("app CLI: top-level help, version and invalid flag", "requires --expect-top-level-cli on a build with those commands")
            runtime_checks(box, args.release, docs, args.window)
            if args.ui:
                ui_checks(box, args.app)
            else:
                skip("ui: scripted key chords and palette", "needs --ui (GPU)")
        except Exception as error:  # a check that aborts is a failure, and the report is still written
            check("runtime: the checks ran to the end", False, f"{type(error).__name__}: {str(error)[:200]}")
        finally:
            if box is not None:
                box.cleanup()
    failed = [r for r in RESULTS if r["status"] == "FAIL"]
    counts = {s: sum(r["status"] == s for r in RESULTS) for s in ("PASS", "FAIL", "SKIP", "INFO")}
    print(f"\nrelease {args.release}: {counts}")
    if args.report:
        args.report.write_text(json.dumps({"release": args.release, "counts": counts, "results": RESULTS}, indent=2))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
