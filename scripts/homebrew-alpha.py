#!/usr/bin/env python3
"""Render the Homebrew alpha cask from the final macOS release archive."""

import argparse
import hashlib
import plistlib
import re
from pathlib import Path
from zipfile import BadZipFile, ZipFile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path, help="final signed and stapled app zip")
    args = parser.parse_args()
    archive = args.archive
    match = re.fullmatch(
        r"Seyal-((?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*))-alpha\.([1-9][0-9]*)-darwin-arm64\.app\.zip",
        archive.name,
    )
    if not match:
        parser.error("expected Seyal-X.Y.Z-alpha.N-darwin-arm64.app.zip")
    bundle_version, alpha = match.groups()
    try:
        with ZipFile(archive) as bundle:
            plist = plistlib.loads(bundle.read("Seyal.app/Contents/Info.plist"))
            if (
                plist.get("CFBundleIdentifier") != "dev.seyal.term"
                or plist.get("CFBundleExecutable") != "seyal-term"
                or plist.get("CFBundleShortVersionString") != bundle_version
                or not bundle.getinfo("Seyal.app/Contents/MacOS/seyal-term").file_size
            ):
                parser.error("the Seyal.app bundle identity or version does not match the archive")
        with archive.open("rb") as source:
            checksum = hashlib.file_digest(source, "sha256").hexdigest()
    except (OSError, BadZipFile, KeyError, plistlib.InvalidFileException) as error:
        parser.error(str(error))

    version = f"{bundle_version}-alpha.{alpha}"
    print(f'''cask "seyal-alpha" do
  version "{version}"
  sha256 "{checksum}"

  url "https://github.com/seyal-org/seyal/releases/download/v#{{version}}/Seyal-#{{version}}-darwin-arm64.app.zip"
  name "Seyal Alpha"
  desc "Native terminal and agent execution workspace"
  homepage "https://github.com/seyal-org/seyal"

  depends_on arch: :arm64

  app "Seyal.app"
  binary "#{{appdir}}/Seyal.app/Contents/MacOS/seyal-term", target: "seyal"
end''')


if __name__ == "__main__":
    main()
