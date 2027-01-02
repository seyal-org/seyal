#!/usr/bin/env python3
"""Drive the bundled app on a disposable Mac the way a person does, and check what macOS shows.

Issues #650 (Dock and app switcher), #373 (menu items macOS adds), #667 (pane colours) and #720
(selection). It opens the bundle through Launch Services, posts key and pointer events at the HID
event tap, reads the Dock, the menus and Launch Services, and hands a live service off twice.

It takes over the keyboard, the pointer and the clipboard, so it runs only on a hosted CI runner,
or with --disposable-mac. The calling program needs the Accessibility permission; hosted runners
grant it. Nothing is skipped: a missing permission fails.
"""

import argparse
from contextlib import ExitStack
import ctypes
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import zlib

APP_ID = "dev.seyal.term.dev"
SHIFT, CTRL, ALT, CMD = 1 << 17, 1 << 18, 1 << 19, 1 << 20
ESCAPE = 53
LETTERS = dict(zip("asdfhgzxcv", range(10))) | dict(
    b=11, q=12, w=13, e=14, r=15, y=16, t=17, o=31, u=32, i=34, p=35, l=37, j=38, k=40, n=45, m=46)
# The chords of the items macOS adds, as docs/menu-bar-checks.md records them: title, key and the
# Accessibility modifier bits (1 Shift, 2 Option, 4 Control, 8 no Command, 16 Globe). The Rust test
# `the_chords_macos_adds_to_the_menus_take_no_other_command` checks them against the key table.
SYSTEM_CHORDS = {("Enter Full Screen", "F", 4), ("Emoji & Symbols", " ", 4)}
GLOBE = 16
# Channels at their limits come through any colour conversion unchanged.
START, END = b"\xff\0\xff", b"\0\xff\xff"
LONG = "S" + "abcdefghij" * 40 + "E"
MARKED = (f"printf '\\033[48;2;255;0;255m{LONG[0]}\\033[0m{LONG[1:-1]}"
          f"\\033[48;2;0;255;255m{LONG[-1]}\\033[0m\\r\\nnext line\\r\\n'")


def wait_for(what, check, timeout=30):
    deadline = time.monotonic() + timeout
    while True:
        value = check()
        if value:
            return value
        if time.monotonic() > deadline:
            raise AssertionError(f"timed out waiting for {what}; last seen: {value!r}")
        time.sleep(0.1)


def run(*args, env=None, check=True):
    done = subprocess.run([str(a) for a in args], env=env, capture_output=True, text=True, timeout=60)
    if check and done.returncode != 0:
        raise AssertionError(f"{args}: exit {done.returncode}: {done.stdout} {done.stderr}")
    return done.stdout


def osa(script):
    """The JSON a JavaScript for Automation function body returns."""
    return json.loads(run("/usr/bin/osascript", "-l", "JavaScript", "-e",
                          f"function run() {{ const se = Application('System Events'); {script} }}"))


# --- what macOS shows ---

def launch_services():
    """[(pid, bundle ID, type)] of every application Launch Services knows."""
    apps = []
    for block in re.split(r"(?m)^\s*\d+\) ", run("lsappinfo", "list"))[1:]:
        pid = re.search(r"\bpid = (\d+)", block)
        kind = re.search(r'\btype="(\w+)"', block)
        bundle = re.search(r'\bbundleID="([^"]*)"', block)
        if pid and kind:
            apps.append((int(pid[1]), bundle[1] if bundle else "", kind[1]))
    return apps


def running_in_dock():
    """Names of the Dock's entries for running applications."""
    return osa("""
        const names = [];
        for (const tile of se.processes.byName('Dock').lists[0].uiElements()) {
            let running = false;
            try { running = tile.attributes.byName('AXIsApplicationRunning').value(); } catch (e) {}
            if (running) names.push(String(tile.name()));
        }
        return JSON.stringify(names);""")


def switcher_pids(bundle_prefix=APP_ID):
    """Our applications that the Dock and Cmd+Tab list: Launch Services' Foreground type."""
    return [pid for pid, bundle, kind in launch_services()
            if bundle.startswith(bundle_prefix) and kind == "Foreground"]


def require_empty_switcher():
    pids = switcher_pids()
    assert not pids, f"pre-existing Seyal Dev window(s) in Launch Services: {pids}"


def assert_no_dock_entry(service_pid, when):
    # Registering with the Dock can follow the call that causes it, so look for a while.
    for _ in range(6):
        listed = launch_services()
        assert not [a for a in listed if a[1].startswith(APP_ID) and a[2] == "Foreground"], (when, listed)
        assert not [a for a in listed if a[0] == service_pid and a[2] == "Foreground"], (when, listed)
        dock = running_in_dock()
        assert "Finder" in dock, f"the Dock could not be read: {dock}"
        assert not [name for name in dock if "seyal" in name.lower()], (when, dock)
        time.sleep(0.5)
    print(f"ok: no Dock or app switcher entry {when}")


# --- input ---

class Point(ctypes.Structure):
    _fields_ = [("x", ctypes.c_double), ("y", ctypes.c_double)]


class Input:
    """Key and pointer events posted where the hardware's events enter the window server."""

    def __init__(self):
        cg = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
        cf = ctypes.CDLL("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
        cg.CGPreflightPostEventAccess.restype = ctypes.c_bool
        cg.CGPreflightPostEventAccess.argtypes = []
        cg.CGEventCreateKeyboardEvent.restype = ctypes.c_void_p
        cg.CGEventCreateKeyboardEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint16, ctypes.c_bool]
        cg.CGEventCreateMouseEvent.restype = ctypes.c_void_p
        cg.CGEventCreateMouseEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint32, Point, ctypes.c_uint32]
        cg.CGEventSetFlags.restype = None
        cg.CGEventSetFlags.argtypes = [ctypes.c_void_p, ctypes.c_uint64]
        cg.CGEventPost.restype = None
        cg.CGEventPost.argtypes = [ctypes.c_uint32, ctypes.c_void_p]
        cf.CFRelease.restype = None
        cf.CFRelease.argtypes = [ctypes.c_void_p]
        self.cg, self.cf = cg, cf
        assert cg.CGPreflightPostEventAccess(), "this program may not post events (Accessibility permission)"

    def _post(self, event, flags):
        assert event, "the event could not be created"
        self.cg.CGEventSetFlags(event, flags)
        self.cg.CGEventPost(0, event)  # kCGHIDEventTap
        self.cf.CFRelease(event)
        time.sleep(0.03)

    def key(self, code, flags=0):
        for down in (True, False):
            self._post(self.cg.CGEventCreateKeyboardEvent(None, code, down), flags)

    def drag(self, start, end, flags=0):
        shift_key, moved, down, up, dragged = 56, 5, 1, 2, 6
        if flags & SHIFT:
            self._post(self.cg.CGEventCreateKeyboardEvent(None, shift_key, True), flags)
        steps = [(moved, start), (down, start)]
        for n in range(1, 11):
            steps.append((dragged, tuple(a + (b - a) * n / 10 for a, b in zip(start, end))))
        steps.append((up, end))
        for kind, at in steps:
            self._post(self.cg.CGEventCreateMouseEvent(None, kind, Point(*at), 0), flags)
        if flags & SHIFT:
            self._post(self.cg.CGEventCreateKeyboardEvent(None, shift_key, False), 0)


def clipboard():
    return run("pbpaste")


# --- frames ---

def read_png(path):
    """(width, height, rows of RGB bytes) of an 8-bit RGB PNG, the only kind ui.screenshot writes."""
    data = path.read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", path
    width, height, depth, colour, _, _, interlace = struct.unpack(">IIBBBBB", data[16:29])
    assert (depth, colour, interlace) == (8, 2, 0), (depth, colour, interlace)
    at, packed = 8, b""
    while at < len(data):
        size, kind = struct.unpack(">I4s", data[at:at + 8])
        if kind == b"IDAT":
            packed += data[at + 8:at + 8 + size]
        at += size + 12
    raw, stride, rows = zlib.decompress(packed), width * 3, []
    before = bytes(stride)
    for y in range(height):
        kind = raw[y * (stride + 1)]
        line = bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for i in range(stride):
            left = line[i - 3] if i >= 3 else 0
            up, corner = before[i], before[i - 3] if i >= 3 else 0
            if kind == 1:
                guess = left
            elif kind == 2:
                guess = up
            elif kind == 3:
                guess = (left + up) // 2
            elif kind == 4:
                guess = min((abs(up - corner), 0, left), (abs(left - corner), 1, up),
                            (abs(left + up - 2 * corner), 2, corner))[2]
            else:
                break
            line[i] = (line[i] + guess) & 255
        before = bytes(line)
        rows.append(before)
    return width, height, rows


def box_of(frame, colour):
    """(left, top, right, bottom) of the pixels of this colour, or None."""
    found = []
    for y, row in enumerate(frame[2]):
        at = row.find(colour)
        while at >= 0:
            if at % 3 == 0:
                found.append((at // 3, y))
            at = row.find(colour, at + 1)
    if not found:
        return None
    xs, ys = [p[0] for p in found], [p[1] for p in found]
    return min(xs), min(ys), max(xs) + 1, max(ys) + 1


# The part of a pane that is empty below the marked line and that no notice reaches with its shadow:
# notices stack at the right. As shares of the frame: left, top, right, bottom.
EMPTY = (0.33, 0.5, 0.5, 0.9)


def off_theme(frame, theme, area):
    """((x, y), colour) of the sampled points of this area that are not on the theme's background."""
    width, height, rows = frame
    left, top, right, bottom = area
    found = []
    for y in range(int(top * height), int(bottom * height), 8):
        for x in range(int(left * width), int(right * width), 8):
            colour = tuple(rows[y][3 * x:3 * x + 3])
            if max(abs(a - b) for a, b in zip(colour, theme)) > 2:
                found.append(((x, y), colour))
    return found


# --- the app ---

class Seyal:
    def __init__(self, app, root):
        self.app, self.root = app, root
        self.bin = app / "Contents/MacOS/seyal-term"
        self.helper = app / "Contents/Helpers/SeyalService.app/Contents/MacOS/seyal-term-service"
        runtime = root / "run"
        runtime.mkdir(mode=0o700)
        self.env = {"HOME": str(root), "XDG_RUNTIME_DIR": str(runtime), "SHELL": "/bin/sh",
                    "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "LANG": "en_US.UTF-8", "TERM": "xterm-256color"}
        self.shots = 0

    def ctl(self, action, params=None):
        return json.loads(run(self.bin, "--ctl", action, json.dumps(params or {}), env=self.env))

    def try_ctl(self, action, params=None):
        try:
            return self.ctl(action, params)
        except AssertionError:
            return None

    def service_pid(self):
        return self.ctl("handoff.snapshot")["snapshot"]["daemon"]["pid"]

    def fixture_window_pids(self):
        """The foreground processes using this run's private bundle, including an early launch."""
        owned = []
        for pid in switcher_pids():
            command = run("/bin/ps", "-ww", "-p", pid, "-o", "comm=", check=False).strip()
            if command and Path(command).resolve() == self.bin:
                owned.append(pid)
        return owned

    def close_fixture_windows(self):
        for pid in self.fixture_window_pids():
            run("/bin/kill", pid, check=False)

    def open_window(self):
        """What a click on the app in Finder or the Dock does; returns the window's process."""
        require_empty_switcher()
        extra = [arg for item in self.env.items() for arg in ("--env", "=".join(item))]
        run("open", *extra, self.app)
        pids = wait_for("the fixture window in Launch Services", self.fixture_window_pids)
        assert len(pids) == 1 and pids == switcher_pids(), launch_services()
        pid = pids[0]
        wait_for("the fixture's focused window", lambda: any(
            w["focused"] and w["id"] == f"window-{pid}" for w in self.try_ctl("window.list") or []), 60)
        wait_for("the window in the Dock", lambda: [n for n in running_in_dock() if "seyal" in n.lower()])
        return pid

    def tab(self, script, *args):
        """A new tab, shown in the window, whose terminal runs this shell script."""
        made = self.ctl("tab.create", {"workspace": self.workspace, "cwd": str(self.root),
                                       "argv": ["/bin/sh", "-c", script, "seyal-test", *map(str, args)]})
        panes = self.ctl("layout.get")["model"]["panes"]
        return made["tab"], next(p["session"] for p in panes if p["id"] == made["pane"])

    def show(self, tab, session):
        self.ctl("tab.activate", {"tab": tab})
        wait_for("the pane in the focused window", lambda: any(
            w["focused"] and w["session"] == session for w in self.ctl("window.list")))

    def text(self, session):
        return self.ctl("session.read", {"session": session})["text"]

    def wait_text(self, session, wanted):
        wait_for(f"{wanted!r} in the terminal", lambda: wanted in self.text(session))

    def shell_pid(self, session, tag):
        """Asks the shell itself, through its terminal."""
        self.ctl("session.send_text", {"session": session, "text": f"echo {tag}=$$.\n"})
        return int(wait_for("the shell's answer", lambda: re.search(rf"{tag}=(\d+)\.", self.text(session)))[1])

    def frame(self):
        self.shots += 1
        path = self.root / f"frame-{self.shots}.png"
        window = self.ctl("ui.screenshot", {"path": str(path)})["window"]
        return read_png(path), window

    def frame_with(self, *colours):
        """A settled frame that shows every colour, the box of each on the screen (in points) and the frame."""
        seen = []

        def look():
            frame, window = self.frame()
            boxes = [box_of(frame, c) for c in colours]
            # Twice the same: the window can name a tab's session before it has drawn that tab.
            settled = all(boxes) and seen[-1:] == [boxes]
            seen.append(boxes)
            time.sleep(0.5)
            return (frame, window, boxes) if settled else None
        frame, window, boxes = wait_for("the marks on screen", look)
        scale, at = window["scale"], window["position"]
        return frame, [((l + at["x"]) / scale, (t + at["y"]) / scale, (r + at["x"]) / scale, (b + at["y"]) / scale)
                       for l, t, r, b in boxes]

    def wait_size(self, session):
        """The window sends a shown terminal its size from a worker: wait until it stops changing."""
        seen = []

        def settled():
            read = self.ctl("session.read", {"session": session})
            seen.append((read["cols"], read["rows"]))
            time.sleep(0.5)
            return len(seen) > 2 and len(set(seen[-3:])) == 1
        wait_for("a settled terminal size", settled)

    def diagnose(self):
        """What a failed run leaves to read, since its files are deleted with it."""
        print("window.list:", self.try_ctl("window.list"))
        for session in (self.try_ctl("session.list") or []):
            read = self.try_ctl("session.read", {"session": session["session"]}) or {}
            print(f"{session['session']} {read.get('cols')}x{read.get('rows')}:", repr(read.get("text", ""))[-600:])
        for log in self.root.rglob("*.log"):
            print(f"--- {log.relative_to(self.root)}")
            print(log.read_text(errors="replace")[-3000:])

    def marked_tab(self, before, after, *args):
        """A shown tab with the marked line, printed once the window has given the terminal its size."""
        tab, session = self.tab(f"read start; {before}{MARKED}; {after}", *args)
        self.show(tab, session)
        self.wait_size(session)
        self.ctl("session.send_text", {"session": session, "text": "\n"})
        self.wait_text(session, "next line")
        return tab, session


def older_app(app, directory):
    """A stand-in for a build from before the helper: its service has the window app's own identity."""
    old = directory / app.name
    shutil.copytree(app, old, symlinks=True)
    shutil.rmtree(old / "Contents/Helpers")
    (old / "Contents/MacOS/seyal-term").rename(old / "Contents/MacOS/seyal-term-old")
    path = old / "Contents/Info.plist"
    info = plistlib.loads(path.read_bytes())
    assert info["CFBundleIdentifier"] == APP_ID, info
    path.write_bytes(plistlib.dumps(info | {"CFBundleExecutable": "seyal-term-old"}))
    run("codesign", "--force", "--sign", "-", old)
    return old / "Contents/MacOS/seyal-term-old"


def hand_off(seyal, **params):
    before = seyal.service_pid()
    seyal.ctl("handoff.live", params)
    wait_for("the successor", lambda: seyal.try_ctl("core.info"))
    pid = seyal.service_pid()
    assert pid != before
    command = run("/bin/ps", "-ww", "-p", pid, "-o", "comm=").strip()
    assert Path(command).resolve() == seyal.helper, command
    return pid


def check_menus(window_pid):
    """#373: no menu item takes a chord from the terminal, whoever added it."""
    items = osa(f"""
        const found = [];
        const read = (item, name) => {{ try {{ return item.attributes.byName(name).value(); }} catch (e) {{ return null; }} }};
        const walk = (menu, path) => {{
            for (const item of menu.menuItems()) {{
                const shown = item.name();
                if (!shown) continue;
                // Seyal's items show their shortcut as text after the name: "Copy    \u2318C".
                const title = shown.split('    ')[0];
                found.push({{menu: path, title, enabled: item.enabled(), key: read(item, 'AXMenuItemCmdChar'),
                    code: read(item, 'AXMenuItemCmdVirtualKey'), mods: read(item, 'AXMenuItemCmdModifiers')}});
                if (item.menus.length) walk(item.menus[0], path + ' > ' + title);
            }}
        }};
        const app = se.processes.whose({{unixId: {window_pid}}})[0];
        for (const top of app.menuBars[0].menuBarItems().slice(1)) walk(top.menus[0], top.name());
        return JSON.stringify(found);""")
    print("menu items with a shortcut, and the ones macOS adds to Edit and View:")
    for i in items:
        if i["key"] or i["code"] or i["menu"].startswith(("Edit", "View")):
            print("   ", json.dumps(i, ensure_ascii=False))
    titles = {i["title"] for i in items}
    assert {"New Tab", "Copy", "Minimize", "Quit Seyal Dev"} <= titles, f"not Seyal's menus: {titles}"
    assert "Enter Full Screen" in titles, "macOS's own items were not read"
    assert not {"Show Tab Bar", "Show All Tabs"} & titles, titles
    # The terminal has no use for a chord with the Globe key: macOS keeps those.
    taken = {(i["title"], " " if i["code"] == 49 else (i["key"] or "").upper() or i["code"], i["mods"] or 0)
             for i in items if (i["key"] or i["code"]) and not (i["mods"] or 0) & GLOBE}
    unknown = taken - SYSTEM_CHORDS
    assert not unknown, f"decide on these and record them in docs/menu-bar-checks.md: {unknown}"
    print("ok: only the recorded macOS items carry a shortcut")


def check_keys(seyal, window_pid, hid):
    """#373: chords pressed with the window in front reach the program in the terminal."""
    got = seyal.root / "keys.bin"
    tab, session = seyal.tab('stty raw -echo; printf READY; exec cat > "$1"', got)
    seyal.wait_text(session, "READY")
    seyal.show(tab, session)
    want = b""
    for n, letter in enumerate("abcdefghijklmnopqrstuvwxyz", 1):
        hid.key(LETTERS[letter], CTRL)
        want += bytes([n])
        wait_for(f"Ctrl+{letter} in the program", lambda: len(got.read_bytes()) >= len(want), 10)
        assert got.read_bytes() == want, f"after Ctrl+{letter}: {got.read_bytes()!r}"
    # Seyal frees the usual Hide and Minimize chords: they are its own pane focus and layout keys,
    # and the second opens the palette, which Escape closes.
    for chord, then in (("h", ()), ("m", (ESCAPE,))):
        before = len(got.read_bytes())
        hid.key(LETTERS[chord], CMD)
        time.sleep(1)
        state = osa(f"""const app = se.processes.whose({{unixId: {window_pid}}})[0];
            return JSON.stringify([app.visible(), app.windows().map(w => w.attributes.byName('AXMinimized').value())]);""")
        assert state == [True, [False]], f"Cmd+{chord.upper()} hid or minimised the window: {state}"
        for code in then:
            hid.key(code)
            time.sleep(1)
        hid.key(LETTERS["a"])
        wait_for(f"typing after Cmd+{chord.upper()}", lambda: got.read_bytes()[before:].endswith(b"a"), 10)
    print("ok: every Ctrl+letter arrived once, and Cmd+H and Cmd+M left the window alone")

    def full_screen():
        # None while macOS moves the window to or from its own Space.
        return osa(f"try {{ return JSON.stringify(se.processes.whose({{unixId: {window_pid}}})[0]"
                   ".windows[0].attributes.byName('AXFullScreen').value()); } catch (e) { return 'null'; }")
    wait_for("a window that is not full screen", lambda: full_screen() is False)
    for wanted in (True, False):
        hid.key(LETTERS["f"], CTRL | CMD)
        wait_for(f"full screen: {wanted}", lambda: full_screen() is wanted)
        time.sleep(2)  # a second toggle, by the menu and by Seyal, would undo the first
        assert full_screen() is wanted, "Ctrl+Cmd+F toggled full screen twice"
    print("ok: Ctrl+Cmd+F toggles full screen once")


def check_selection(seyal, hid, tab, session, where, flags=0):
    """#720: a drag over a wrapped line, either way, copies exactly that line."""
    seyal.show(tab, session)
    _, (start, end) = seyal.frame_with(START, END)
    assert end[1] > start[1], "the line did not wrap"
    # Just inside the outer edge of the first and of the last cell.
    first = (start[0] + 1, (start[1] + start[3]) / 2)
    last = (end[2] - 1, (end[1] + end[3]) / 2)
    for name, (a, b) in {"forward": (first, last), "backward": (last, first)}.items():
        subprocess.run(["pbcopy"], input=b"not copied", check=True, timeout=10)
        hid.drag(a, b, flags)
        hid.key(LETTERS["c"], CMD)
        copied = wait_for("a copy", lambda: {"not copied": ""}.get(text := clipboard(), text), 10)
        assert copied == LONG, f"{where}, {name}: copied {copied!r}"
    print(f"ok: a drag either way copied the whole wrapped line and no more {where}")


def window_words(window_pid):
    """What a screen reader finds in the window, without the long text of the terminals. Only for
    the log: a window that cannot be read does not fail the test."""
    script = f"""
        const found = [];
        const walk = (element, depth) => {{
            if (depth > 12 || found.length > 200) return;
            for (const name of ['AXTitle', 'AXDescription', 'AXValue']) {{
                try {{
                    const words = element.attributes.byName(name).value();
                    if (typeof words === 'string' && words && words.length < 300) found.push(words);
                }} catch (e) {{}}
            }}
            try {{ for (const child of element.uiElements()) walk(child, depth + 1); }} catch (e) {{}}
        }};
        walk(se.processes.whose({{unixId: {window_pid}}})[0].windows[0], 0);
        return JSON.stringify(found);"""
    try:
        return osa(script)
    except (AssertionError, ValueError, subprocess.TimeoutExpired) as error:
        return f"unreadable: {error}"


def check_panes_after_handoff(seyal, window_pid, hid):
    """#667 and #720: a handoff under an open window changes neither colours nor who has the mouse."""
    log = seyal.root / "mouse.bin"
    plain = seyal.marked_tab("", "exec sleep 600")
    agent = seyal.marked_tab("stty raw -echo; printf '\\033[?1049h\\033[?1002h\\033[?1006h\\033[H'; ", 'exec cat > "$1"', log)
    check_selection(seyal, hid, *plain, "in a new pane")

    pid = hand_off(seyal)
    wait_for("the window on the new service",
             lambda: any(w["focused"] for w in seyal.try_ctl("window.list") or []), 60)
    wanted = seyal.ctl("diagnostics.bundle")["theme"]["background"]
    theme = tuple(bytes.fromhex(wanted.lstrip("#")))
    assert min(theme) > 200, f"the test needs a light theme, not {wanted}"
    fresh = seyal.marked_tab("", "exec sleep 600")
    for name, (tab, session) in {"adopted": plain, "adopted program": agent, "new": fresh}.items():
        seyal.show(tab, session)
        (width, height, rows), boxes = seyal.frame_with(START, END)
        other = off_theme((width, height, rows), theme, EMPTY)
        assert not other, f"{name} pane, theme {theme}, also drawn at {other[:5]} and {len(other)} points in all"
        print(f"ok: the {name} pane is drawn on the theme's background {wanted}")
        cards = off_theme((width, height, rows), theme, (0.5, 0.4, 0.95, 0.95))
        if cards:
            print(f"note: something lies over the {name} pane, from {cards[0]} to {cards[-1]} of {width}x{height};",
                  "the window says:", window_words(window_pid))

    check_selection(seyal, hid, *plain, "in a pane kept across the handoff")
    seyal.show(*agent)
    _, (start, end) = seyal.frame_with(START, END)
    middle = [((b[0] + b[2]) / 2, (b[1] + b[3]) / 2) for b in (start, end)]
    log_before = log.read_bytes()
    hid.drag(*middle)
    wait_for("the release in the program", lambda: re.search(rb"\x1b\[<0;\d+;\d+m", log.read_bytes()[len(log_before):]), 10)
    sent = log.read_bytes()[len(log_before):]
    assert sent.startswith(b"\x1b[<0;1;1M") and b"\x1b[<32;" in sent, sent
    print("ok: the program that owned the mouse still gets the press, the drag and the release")
    check_selection(seyal, hid, *agent, "with Shift, over a program that owns the mouse", SHIFT)
    return pid


def self_test():
    """Check preflight and cleanup without launching a window or signalling a process."""
    from unittest.mock import patch

    with (patch.object(sys, "platform", "darwin"),
          patch.object(sys.modules[__name__], "switcher_pids", return_value=[123]),
          patch.object(sys.modules[__name__], "Input") as input_class,
          patch.object(sys.modules[__name__], "run") as command):
        try:
            main(["--disposable-mac"])
        except AssertionError as error:
            assert "pre-existing Seyal Dev" in str(error), error
        else:
            raise AssertionError("a pre-existing window did not stop the test")
        input_class.assert_not_called()
        command.assert_not_called()

    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch).resolve()
        seyal = Seyal(root / "Seyal-Dev.app", root)
        with (patch.object(sys.modules[__name__], "switcher_pids", return_value=[123, 456, 789]),
              patch.object(sys.modules[__name__], "run", side_effect=[
                  "/Applications/Seyal-Dev.app/Contents/MacOS/seyal-term\n",
                  str(seyal.bin) + "\n",
                  "",  # a foreground process that exited while being inspected
                  "",
              ]) as command):
            seyal.close_fixture_windows()
            assert [call.args for call in command.call_args_list if call.args[0] == "/bin/kill"] == [
                ("/bin/kill", 456),
            ]
    print("macOS app fixture ownership self-test passed")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("app", type=Path, nargs="?", default=Path("target/Seyal-Dev.app"))
    parser.add_argument("--disposable-mac", action="store_true",
                        help="this Mac's keyboard, pointer and clipboard may be used")
    parser.add_argument("--self-test", action="store_true", help="check process ownership without using the desktop")
    args = parser.parse_args(argv)
    if args.self_test:
        self_test()
        return
    if sys.platform != "darwin":
        sys.exit("macOS only")
    if not args.disposable_mac and os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
        sys.exit("this takes over the keyboard, pointer and clipboard: pass --disposable-mac to allow it")
    require_empty_switcher()
    hid = Input()
    assert "Finder" in running_in_dock(), "the Dock could not be read (Accessibility permission)"
    with (tempfile.TemporaryDirectory(prefix="seyal-app-", dir="/tmp", ignore_cleanup_errors=True) as scratch,
          ExitStack() as stack):
        root = Path(scratch).resolve()
        (root / "old").mkdir()
        app = args.app.resolve()
        fixture = root / app.name
        shutil.copytree(app, fixture, symlinks=True)
        seyal = Seyal(fixture, root)
        assert seyal.bin.is_file() and seyal.bin.resolve() == seyal.bin, "the fixture needs its own executable"
        stack.callback(lambda: run(seyal.bin, "--stop-all", env=seyal.env, check=False))
        stack.callback(seyal.close_fixture_windows)

        try:
            with (root / "old.log").open("w") as log:
                older = subprocess.Popen([older_app(seyal.app, root / "old"), "--service"], env=seyal.env, cwd=root,
                                         stdin=subprocess.DEVNULL, stdout=log, stderr=log)
            wait_for("the older service", lambda: seyal.try_ctl("core.info"))
            seyal.ctl("settings.set", {"key": "term.theme", "value": "porcelain"})
            seyal.workspace = seyal.ctl("workspace.create", {"name": "Work", "cwd": str(root)})["workspace"]
            shell_tab, shell = seyal.tab("exec /bin/sh")
            shell_pid = seyal.shell_pid(shell, "FIRST")
            registered = [a for a in launch_services() if a[1].startswith(APP_ID)]
            print("older service in Launch Services:", registered)
            if not registered:
                print("note: the stand-in never registered, so this run does not show a handoff removing an entry")

            service = hand_off(seyal, exe=str(seyal.helper))
            older.wait(timeout=20)
            assert_no_dock_entry(service, "for a service handed off from an older one")
            assert seyal.shell_pid(shell, "HANDED") == shell_pid

            window = seyal.open_window()
            assert seyal.service_pid() == service != window
            check_menus(window)
            check_keys(seyal, window, hid)
            service = check_panes_after_handoff(seyal, window, hid)

            # Quit with the menu, as a person does. The service raises a system notification meanwhile.
            osa(f"""const app = se.processes.whose({{unixId: {window}}})[0];
                const quit = app.menuBars[0].menuBarItems[1].menus[0].menuItems()
                    .find(item => (item.name() || '').split('    ')[0] === 'Quit Seyal Dev');
                if (!quit) throw new Error('no Quit item');
                try {{ quit.click(); }} catch (e) {{}}  // the app may be gone before it answers
                return 'true';""")
            wait_for("the window to quit", lambda: not switcher_pids())
            seyal.ctl("settings.set", {"key": "notify.channel", "value": "system"})
            seyal.ctl("request.create", {"kind": "approve", "title": "Check of the background service"})
            assert_no_dock_entry(service, "after quitting the window")

            again = seyal.open_window()
            assert again != window
            assert seyal.service_pid() == service, "reopening started another service"
            wait_for("the new window", lambda: any(
                w["focused"] and w["id"] == f"window-{again}" for w in seyal.ctl("window.list")))
            seyal.show(shell_tab, shell)
            assert seyal.shell_pid(shell, "REOPENED") == shell_pid
            print("ok: reopening the app opened a window on the same service and shell")
            sessions = {s["session"] for s in seyal.ctl("session.list")}
            assert shell in sessions, sessions
        except BaseException:
            seyal.diagnose()
            raise
    print("The bundled app passed.")


if __name__ == "__main__":
    main()
