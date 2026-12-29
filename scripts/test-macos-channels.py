#!/usr/bin/env python3
"""Exercise the bundled macOS services side by side under one private HOME."""

import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import plistlib
import subprocess
import tempfile
import time
import uuid


def plist(path):
    return plistlib.loads((path / "Contents/Info.plist").read_bytes())


def call(bin_path, env, *args, check=True):
    return subprocess.run([bin_path, *args], env=env, check=check, capture_output=True,
                          text=True, timeout=15)


def ctl(bin_path, env, action, params=None):
    result = call(bin_path, env, "--ctl", action, json.dumps(params or {}), check=False)
    if result.returncode != 0:
        raise RuntimeError(f"{action} via {bin_path}: {result.stdout} {result.stderr}")
    return json.loads(result.stdout)


def clean_up(proc, bin_path, env):
    if proc.poll() is None:
        try:
            call(bin_path, env, "--stop-all", check=False)
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=5)


def wait_ready(proc, bin_path, env, log):
    deadline = time.monotonic() + 20
    while proc.poll() is None and time.monotonic() < deadline:
        if call(bin_path, env, "--ctl", "core.info", check=False).returncode == 0:
            return
        time.sleep(0.05)
    raise RuntimeError(f"{bin_path} did not start: {log.read_text()}")


def start(root, app, directory, title, bundle_id, env, stack):
    helper = app / "Contents/Helpers/SeyalService.app"
    assert plist(app)["CFBundleDisplayName"] == title
    assert plist(app)["CFBundleIdentifier"] == bundle_id
    assert plist(helper)["CFBundleIdentifier"] == bundle_id + ".service"
    assert (app / "Contents/Resources/Seyal.icns").is_file()
    subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True)
    bin_path = app / "Contents/MacOS/seyal-term"
    log = root / f"{directory}.log"
    with log.open("w") as out:
        proc = subprocess.Popen([bin_path, "--service"], env=env, cwd=root,
                                stdin=subprocess.DEVNULL, stdout=out, stderr=out)
    stack.callback(clean_up, proc, bin_path, env)
    wait_ready(proc, bin_path, env, log)
    assert (root / "run" / directory / "core.sock").is_socket()
    assert Path(ctl(bin_path, env, "config.path")["path"]) == root / ".config" / directory / "config.toml"
    ws = ctl(bin_path, env, "workspace.create", {"name": directory, "cwd": str(root)})["workspace"]
    ctl(bin_path, env, "tab.create", {"workspace": ws, "argv": ["/bin/sh"], "cwd": str(root)})
    assert (root / ".local/state" / f"{directory}-next" / "terminal-runtime.json").is_file()
    return bin_path, proc


def verify_shell(bin_path, env, directory):
    workspaces = ctl(bin_path, env, "layout.get")["model"]["workspaces"]
    assert [ws["name"] for ws in workspaces] == [directory]
    sessions = ctl(bin_path, env, "session.list")
    assert len(sessions) == 1
    session = sessions[0]["session"]
    nonce = uuid.uuid4().hex
    reply = f"{directory}: {nonce}"
    command = f"printf '%s: %s\\n' '{directory}' '{nonce}'\n"
    ctl(bin_path, env, "session.send_text", {"session": session, "text": command})
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        if reply in ctl(bin_path, env, "session.read", {"session": session})["text"]:
            return
        time.sleep(0.05)
    raise RuntimeError(f"{directory} shell did not respond")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", type=Path, nargs="?", default=Path("target"))
    args = parser.parse_args()
    apps = [
        ("Seyal.app", "seyal", "Seyal", "dev.seyal.term"),
        ("Seyal Beta.app", "seyal-beta", "Seyal Beta", "dev.seyal.term.beta"),
        ("Seyal-Dev.app", "seyal-dev", "Seyal Dev", "dev.seyal.term.dev"),
    ]
    target = args.target.resolve()
    with tempfile.TemporaryDirectory(prefix="seyal-channels-", dir="/tmp") as scratch, ExitStack() as stack:
        root = Path(scratch).resolve()
        runtime = root / "run"
        runtime.mkdir(mode=0o700)
        env = {"HOME": str(root), "XDG_RUNTIME_DIR": str(runtime),
               "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "LANG": "en_US.UTF-8", "TERM": "xterm-256color"}
        services = {}
        for filename, directory, title, bundle_id in apps:
            services[directory] = start(root, target / filename, directory, title, bundle_id, env, stack)
        for directory, (bin_path, _) in services.items():
            verify_shell(bin_path, env, directory)

        beta, proc = services["seyal-beta"]
        assert "1 service(s) stopped" in call(beta, env, "--stop-all").stdout
        assert proc.wait(timeout=10) == 0
        assert call(beta, env, "--ctl", "core.info", check=False).returncode != 0
        for directory in ("seyal", "seyal-dev"):
            bin_path, proc = services[directory]
            assert proc.poll() is None
            verify_shell(bin_path, env, directory)
    print("Production, beta and dev ran independently. Stopping Beta left both other shells running.")


if __name__ == "__main__":
    main()
