#!/usr/bin/env python3
"""Exercise the bundled macOS services side by side under one private HOME."""

import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import plistlib
import shlex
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
    launched = subprocess.check_output(["/bin/ps", "-ww", "-p", str(proc.pid), "-o", "comm="], text=True).strip()
    assert Path(launched).resolve() == helper / "Contents/MacOS/seyal-term-service", launched
    assert (root / "run" / directory / "core.sock").is_socket()
    assert Path(ctl(bin_path, env, "config.path")["path"]) == root / ".config" / directory / "config.toml"
    ws = ctl(bin_path, env, "workspace.create", {"name": directory, "cwd": str(root)})["workspace"]
    ctl(bin_path, env, "tab.create", {"workspace": ws, "argv": ["/bin/sh"], "cwd": str(root)})
    assert (root / ".local/state" / f"{directory}-next" / "terminal-runtime.json").is_file()
    return bin_path, proc


def run_in_shell(bin_path, env, command, expected):
    sessions = ctl(bin_path, env, "session.list")
    assert len(sessions) == 1
    session = sessions[0]["session"]
    ctl(bin_path, env, "session.send_text", {"session": session, "text": command + "\n"})
    deadline = time.monotonic() + 5
    text = ""
    while time.monotonic() < deadline:
        text = ctl(bin_path, env, "session.read", {"session": session})["text"]
        if expected in text:
            return
        time.sleep(0.05)
    raise RuntimeError(f"{bin_path}: missing {expected!r} in shell output: {text}")


def verify_refusal(bin_path, env, command):
    nonce = uuid.uuid4().hex[:12]
    # Check the complete error before the terminal can wrap it. The marker cannot
    # match the shell's echo of the printf arguments.
    check = (
        f"output=$({command} 2>&1); status=$?; "
        """if [ $status -ne 0 ] && printf '%s' "$output" | grep -Fq 'different Seyal channel'; """
        f"""then printf '\\n%s:%s\\n' refused '{nonce}'; else printf '%s\\n' "$output"; fi"""
    )
    run_in_shell(bin_path, env, check, f"refused:{nonce}")


def verify_shell(bin_path, env, directory):
    workspaces = ctl(bin_path, env, "layout.get")["model"]["workspaces"]
    assert [ws["name"] for ws in workspaces] == [directory]
    nonce = uuid.uuid4().hex
    run_in_shell(bin_path, env, f"printf '%s: %s\\n' '{directory}' '{nonce}'", f"{directory}: {nonce}")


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

        for origin, (bin_path, _) in services.items():
            for destination, (_, destination_proc) in services.items():
                if origin == destination:
                    continue
                foreign = runtime / destination / "core.sock"
                override = dict(env, SEYAL_SOCKET=str(foreign))
                result = call(bin_path, override, "--ctl", "config.path", check=False)
                assert result.returncode != 0 and "different Seyal channel" in result.stderr, result
                result = call(bin_path, override, "--ctl", "core.stop", check=False)
                assert result.returncode != 0 and "different Seyal channel" in result.stderr, result
                result = call(bin_path, override, "--stop-all", check=False)
                assert result.returncode != 0, result
                assert destination_proc.poll() is None and foreign.is_socket()

        for origin, (bin_path, _) in services.items():
            for destination, (other, _) in services.items():
                if origin != destination:
                    command = f"{shlex.quote(str(other))} --ctl config.path"
                    verify_refusal(bin_path, env, command)
        beta, _ = services["seyal-beta"]
        prod, _ = services["seyal"]
        report = {"id": "foreign-window", "socket": str(runtime / "seyal-beta/core.sock"), "focused": False}
        result = call(prod, env, "--ctl", "window.report", json.dumps(report), check=False)
        assert result.returncode != 0 and "different Seyal channel" in result.stderr, result
        assert not ctl(prod, env, "window.list")

        production_state = root / "production-custom"
        production_state.mkdir(mode=0o700)
        owner = production_state / ".seyal-channel"
        owner.write_text("seyal")
        owner.chmod(0o600)
        sentinel = b"production log\n" * 80000
        log = production_state / "service-foreign.log"
        log.write_bytes(sentinel)
        state_override = dict(env, SEYAL_STATE_DIR=str(production_state))
        result = call(beta, state_override, "session", "start", "foreign", check=False)
        assert result.returncode != 0 and "another channel" in result.stderr, result
        assert log.read_bytes() == sentinel
        assert not (production_state / "sessions").exists()

        production_config = root / ".config/seyal/config.toml"
        production_config.parent.mkdir(parents=True, exist_ok=True)
        production_config.write_text("version = 1\n")
        config_override = dict(env, SEYAL_CONFIG=str(production_config))
        result = call(beta, config_override, "--service", "--session", "foreign-config", check=False)
        assert result.returncode != 0 and "belongs to seyal" in result.stderr, result
        assert production_config.read_text() == "version = 1\n"
        config_alias = root / "config-alias"
        config_alias.symlink_to(production_config.parent, target_is_directory=True)
        nested = config_alias / "not-created" / "config.toml"
        result = call(beta, dict(env, SEYAL_CONFIG=str(nested)), "--service",
                      "--session", "foreign-config", check=False)
        assert result.returncode != 0 and "belongs to seyal" in result.stderr, result
        assert not nested.parent.exists()

        prod, _ = services["seyal"]
        beta, _ = services["seyal-beta"]
        verify_refusal(prod, env, f"{shlex.quote(str(beta))} --stop-all")
        ctl(beta, env, "core.info")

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
