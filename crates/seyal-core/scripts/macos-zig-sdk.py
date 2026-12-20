#!/usr/bin/env python3
"""Prepare a Zig 0.15.2-compatible macOS SDK overlay when the active SDK dropped
arm64-macos from libSystem.tbd (Xcode / CLT 26.4 and later). Prints the wrapper
directory for PATH, or nothing when the active SDK is already usable.

Zig 0.15.2 looks up aarch64-macos as arm64-macos. Newer SDKs list only
arm64e-macos, so the linker never sees libSystem symbols. The overlay keeps the
real SDK headers and libraries, and rewrites TBD target lists so arm64-macos is
present beside arm64e-macos. rustc still uses the real SDK.
"""
from __future__ import annotations

import argparse
import os
import shutil
import stat
import subprocess
import sys
import tempfile

STAMP_NAME = ".stamp"
OVERLAY_FORMAT = "1"


def sdk_path() -> str:
    out = subprocess.check_output(
        ["xcrun", "--sdk", "macosx", "--show-sdk-path"], text=True
    ).strip()
    return os.path.realpath(out)


def tbd_needs_overlay(tbd_text: str) -> bool:
    for line in tbd_text.splitlines():
        if "targets:" not in line or "[" not in line or "]" not in line:
            continue
        body = line.split("[", 1)[1].split("]", 1)[0]
        tokens = [part.strip() for part in body.split(",") if part.strip()]
        return "arm64e-macos" in tokens and "arm64-macos" not in tokens
    return False


def patch_tbd(text: str) -> str:
    lines = []
    for line in text.splitlines(True):
        if "targets:" in line and "[" in line and "]" in line:
            pre, rest = line.split("[", 1)
            body, post = rest.split("]", 1)
            parts = [part.strip() for part in body.split(",") if part.strip()]
            rewritten = []
            for part in parts:
                if part == "arm64e-macos" and "arm64-macos" not in parts:
                    rewritten.append("arm64-macos")
                if part == "arm64e-maccatalyst" and "arm64-maccatalyst" not in parts:
                    rewritten.append("arm64-maccatalyst")
                rewritten.append(part)
            newline = "\n" if line.endswith("\n") else ""
            if line.endswith("\r\n"):
                newline = "\r\n"
            line = pre + "[ " + ", ".join(rewritten) + " ]" + post.rstrip("\r\n") + newline
        lines.append(line)
    return "".join(lines)


def copy_sdk(src: str, dst: str) -> None:
    os.makedirs(dst, exist_ok=True)
    with os.scandir(src) as entries:
        for entry in entries:
            target = os.path.join(dst, entry.name)
            if entry.is_symlink():
                os.symlink(os.readlink(entry.path), target)
            elif entry.is_dir(follow_symlinks=False):
                copy_sdk(entry.path, target)
            elif entry.name.endswith(".tbd"):
                with open(entry.path, "r", encoding="utf-8", errors="replace") as fh:
                    text = fh.read()
                with open(target, "w", encoding="utf-8") as fh:
                    fh.write(patch_tbd(text))
            else:
                os.symlink(entry.path, target)


def write_executable(path: str, contents: str) -> None:
    with open(path, "w", encoding="utf-8") as fh:
        fh.write(contents)
    os.chmod(path, os.stat(path).st_mode | stat.S_IEXEC)


def prepare(root: str, zig: str) -> str:
    sdk = sdk_path()
    tbd = os.path.join(sdk, "usr", "lib", "libSystem.tbd")
    if not os.path.isfile(tbd):
        return ""
    with open(tbd, "r", encoding="utf-8", errors="replace") as fh:
        if not tbd_needs_overlay(fh.read()):
            return ""

    tools = os.path.join(root, ".tools", "macos-zig-sdk")
    overlay = os.path.join(tools, "overlay")
    bindir = os.path.join(tools, "bin")
    shimdir = os.path.join(tools, "shim")
    stamp_path = os.path.join(tools, STAMP_NAME)
    stamp = f"{OVERLAY_FORMAT}\n{sdk}\n{os.path.getmtime(tbd)}\n{os.path.realpath(zig)}\n"

    reuse = (
        os.path.isfile(stamp_path)
        and open(stamp_path, encoding="utf-8").read() == stamp
        and os.path.isfile(os.path.join(overlay, "usr", "lib", "libSystem.tbd"))
        and os.path.isfile(os.path.join(bindir, "zig"))
        and os.path.isfile(os.path.join(shimdir, "xcrun"))
    )
    if not reuse:
        print("==> preparing a Zig-compatible macOS SDK overlay", file=sys.stderr)
        tmp = tempfile.mkdtemp(prefix="macos-zig-sdk-", dir=os.path.join(root, ".tools"))
        try:
            copy_sdk(sdk, os.path.join(tmp, "overlay"))
            os.makedirs(os.path.join(tmp, "bin"), exist_ok=True)
            os.makedirs(os.path.join(tmp, "shim"), exist_ok=True)
            overlay_real = os.path.join(tmp, "overlay")
            write_executable(
                os.path.join(tmp, "shim", "xcrun"),
                "#!/bin/sh\n"
                'if [ "$1" = "--sdk" ] && [ "$2" = "macosx" ] && [ "$3" = "--show-sdk-path" ]; then\n'
                f'  echo "{overlay_real}"\n'
                "  exit 0\n"
                "fi\n"
                'exec /usr/bin/xcrun "$@"\n',
            )
            write_executable(
                os.path.join(tmp, "bin", "zig"),
                "#!/bin/sh\n"
                f'PATH="{os.path.join(tmp, "shim")}:$PATH"\n'
                "export PATH\n"
                f'exec "{os.path.realpath(zig)}" "$@"\n',
            )
            if os.path.isdir(tools):
                shutil.rmtree(tools)
            os.rename(tmp, tools)
            tmp = ""
            # Wrapper paths must point at the final overlay/shim locations.
            write_executable(
                os.path.join(shimdir, "xcrun"),
                "#!/bin/sh\n"
                'if [ "$1" = "--sdk" ] && [ "$2" = "macosx" ] && [ "$3" = "--show-sdk-path" ]; then\n'
                f'  echo "{overlay}"\n'
                "  exit 0\n"
                "fi\n"
                'exec /usr/bin/xcrun "$@"\n',
            )
            write_executable(
                os.path.join(bindir, "zig"),
                "#!/bin/sh\n"
                f'PATH="{shimdir}:$PATH"\n'
                "export PATH\n"
                f'exec "{os.path.realpath(zig)}" "$@"\n',
            )
            with open(stamp_path, "w", encoding="utf-8") as fh:
                fh.write(stamp)
        finally:
            if tmp and os.path.isdir(tmp):
                shutil.rmtree(tmp)
    return bindir


def self_test() -> None:
    old = "targets:         [ x86_64-macos, arm64-macos, arm64e-macos ]\n"
    new = "targets:         [ x86_64-macos, x86_64-maccatalyst, arm64e-macos, arm64e-maccatalyst ]\n"
    assert not tbd_needs_overlay(old)
    assert tbd_needs_overlay(new)
    patched = patch_tbd(new)
    assert "arm64-macos" in patched and "arm64e-macos" in patched
    assert "arm64-maccatalyst" in patched
    assert patch_tbd(old) == old
    print("macos-zig-sdk self-test ok")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--prepare", action="store_true")
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--root")
    parser.add_argument("--zig")
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return 0
    if not args.prepare or not args.root or not args.zig:
        parser.error("--prepare requires --root and --zig")
    bindir = prepare(args.root, args.zig)
    if bindir:
        print(bindir)
    return 0


if __name__ == "__main__":
    sys.exit(main())
