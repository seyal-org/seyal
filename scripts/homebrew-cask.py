#!/usr/bin/env python3
"""Render a beta or stable Homebrew cask from a macOS release archive."""

import argparse
from datetime import date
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
        r"Seyal-([0-9]{4}\\.[0-9]{2}\\.[0-9]{2}|"
        r"(?:0|[1-9][0-9]*)\\.(?:0|[1-9][0-9]*)\\.(?:0|[1-9][0-9]*)"
        r"(?:-beta\\.(?:0|[1-9][0-9]*))?)-darwin-arm64\\.app\\.zip",
        archive.name,
    )
    if not match:
        parser.error("expected a date or SemVer app archive")
    version = match[1]
    if args.channel == "beta" and "-beta." not in version:
        parser.error("beta archive version must use the beta prerelease suffix")
    if args.channel == "stable" and ("-" in version or version.count(".") != 2):
        parser.error("stable archive version must use MAJOR.MINOR.PATCH SemVer")
    if version.count(".") == 2 and "-beta." not in version:
        parts = version.split(".")
        if not all(part.isdigit() for part in parts):
            parser.error("invalid SemVer version")
    if args.channel == "beta" and version.count(".") != 2:
        parser.error("beta archive version must use MAJOR.MINOR.PATCH-beta.N SemVer")
    if args.channel == "stable" and version.count(".") != 2:
        parser.error("stable archive version must use MAJOR.MINOR.PATCH SemVer")

    try:
        with ZipFile(archive) as bundle:
            plist = plistlib.loads(bundle.read("Seyal.app/Contents/Info.plist"))
            if (
                plist.get("CFBundleIdentifier") != "dev.seyal.term"
                or plist.get("CFBundleExecutable") != "seyal-term"
                or plist.get("CFBundleShortVersionString") != version
                or not bundle.getinfo("Seyal.app/Contents/MacOS/seyal-term").file_size
            ):
                parser.error("the Seyal.app bundle identity or version does not match the archive")
        with archive.open("rb") as source:
            checksum = hashlib.file_digest(source, "sha256").hexdigest()
    except (OSError, BadZipFile, KeyError, plistlib.InvalidFileException) as error:
        parser.error(str(error))

    cask_name = "seyal@beta" if args.channel == "beta" else "seyal"
    print(f'''cask "{cask_name}" do
  version "{version}"
  sha256 "{checksum}"

  url "https://github.com/seyal-org/seyal/releases/download/v{version}/Seyal-{version}-darwin-arm64.app.zip"
  name "Seyal"
  desc "Native terminal and agent execution workspace"
  homepage "https://github.com/seyal-org/seyal"

  depends_on macos: ">= :monterey"
  depends_on arch: :arm64

  app "Seyal.app"
  binary "#{{appdir}}/Seyal.app/Contents/MacOS/seyal-term", target: "seyal"
end''')


if __name__ == "__main__":
    main()
