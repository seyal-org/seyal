#!/usr/bin/env python3
"""Render a Homebrew cask from the final macOS release archive."""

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
    parser.add_argument(
        "--cask-name",
        default="seyal",
        choices=("seyal", "seyal@beta"),
        help="Homebrew cask token for the release channel",
    )
    args = parser.parse_args()
    archive = args.archive
    match = re.fullmatch(r"Seyal-([0-9]{4}\\.[0-9]{2}\\.[0-9]{2})-darwin-arm64\\.app\\.zip", archive.name)
    if not match:
        parser.error("expected Seyal-YYYY.MM.DD-darwin-arm64.app.zip")
    version = match[1]
    try:
        date.fromisoformat(version.replace(".", "-"))
    except ValueError:
        parser.error("the archive version must be a valid calendar date")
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

    print(f'''cask "{args.cask_name}" do
  version "{version}"
  sha256 "{checksum}"

  url "https://github.com/seyal-org/seyal/releases/download/v#{{version}}/Seyal-#{{version}}-darwin-arm64.app.zip"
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
