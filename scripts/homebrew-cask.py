#!/usr/bin/env python3
"""Render a beta or stable Homebrew cask from a macOS release archive."""

import argparse
import hashlib
import plistlib
import re
from pathlib import Path
from zipfile import BadZipFile, ZipFile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path, help="final macOS app zip")
    parser.add_argument("--channel", choices=("beta", "stable"), required=True)
    args = parser.parse_args()
    archive = args.archive
    match = re.fullmatch(
        r"Seyal-((?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)(?:-beta\.(?:0|[1-9][0-9]*))?)-darwin-arm64\.app\.zip",
        archive.name,
    )
    if not match:
        parser.error("expected a SemVer app archive")
    version = match[1]
    if args.channel == "beta" and "-beta." not in version:
        parser.error("beta archive version must use the beta prerelease suffix")
    if args.channel == "stable" and "-beta." in version:
        parser.error("stable archive version must not be a beta prerelease")

    beta = args.channel == "beta"
    name = "Seyal Beta" if beta else "Seyal"
    app = f"{name}.app"
    bundle_id = "dev.seyal.term.beta" if beta else "dev.seyal.term"
    cli = "seyal-beta" if beta else "seyal"

    try:
        with ZipFile(archive) as bundle:
            plist = plistlib.loads(bundle.read(f"{app}/Contents/Info.plist"))
            if (
                plist.get("CFBundleIdentifier") != bundle_id
                or plist.get("CFBundleExecutable") != "seyal-term"
                or plist.get("CFBundleShortVersionString") != version.split("-", 1)[0]
                or plist.get("CFBundleVersion") != version.split("-", 1)[0]
                or not bundle.getinfo(f"{app}/Contents/MacOS/seyal-term").file_size
            ):
                parser.error(f"the {app} bundle identity or version does not match the archive")
        digest = hashlib.sha256()
        with archive.open("rb") as source:
            for chunk in iter(lambda: source.read(1 << 20), b""):
                digest.update(chunk)
        checksum = digest.hexdigest()
    except (OSError, BadZipFile, KeyError, plistlib.InvalidFileException) as error:
        parser.error(str(error))

    cask_name = "seyal@beta" if beta else "seyal"
    print(f'''cask "{cask_name}" do
  version "{version}"
  sha256 "{checksum}"

  url "https://github.com/seyal-org/seyal/releases/download/v{version}/Seyal-{version}-darwin-arm64.app.zip"
  name "{name}"
  desc "Native terminal and agent execution workspace"
  homepage "https://github.com/seyal-org/seyal"

  depends_on macos: ">= :monterey"
  depends_on arch: :arm64

  app "{app}"
  binary "#{{appdir}}/{app}/Contents/MacOS/seyal-term", target: "{cli}"
end''')


if __name__ == "__main__":
    main()
