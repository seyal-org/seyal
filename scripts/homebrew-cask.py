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
        "--channel",
        choices=("alpha", "beta", "stable"),
        required=True,
        help="release channel",
    )
    args = parser.parse_args()
    archive = args.archive
    match = re.fullmatch(
        r"Seyal-([0-9]{4}\\.[0-9]{2}\\.[0-9]{2}|"
        r"(?:0|[1-9][0-9]*)\\.(?:0|[1-9][0-9]*)\\.(?:0|[1-9][0-9]*)(?:-beta\\.(?:0|[1-9][0-9]*))?)-darwin-arm64\\.app\\.zip",
        archive.name,
    )
    if not match:
        parser.error("expected an alpha date or beta/stable SemVer app archive")
    version = match[1]
    if args.channel == "alpha":
        try:
            date.fromisoformat(version.replace(".", "-"))
        except ValueError:
            parser.error("alpha archive version must be a valid calendar date")
    elif args.channel == "beta" and "-beta." not in version:
        parser.error("beta archive version must use the beta prerelease suffix")
    elif args.channel == "stable" and "-" in version:
        parser.error("stable archive version must not be a prerelease")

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
    authorization = ""
    if args.channel == "alpha":
        authorization = '''
  # Contributors need a GitHub token with access to the draft release.
  url "https://github.com/seyal-org/seyal/releases/download/v#{version}/Seyal-#{version}-darwin-arm64.app.zip",
      header: "Authorization: Bearer #{GitHub::API.credentials}"'''
    else:
        authorization = '''
  url "https://github.com/seyal-org/seyal/releases/download/v#{version}/Seyal-#{version}-darwin-arm64.app.zip"'''

    print(f'''cask "{cask_name}" do
  version "{version}"
  sha256 "{checksum}"
{authorization}
  name "Seyal"
  desc "Native terminal and agent execution workspace"
  homepage "https://github.com/seyal-org/seyal"

  depends_on macos: ">= :monterey"
  depends_on arch: :arm64

  app "Seyal.app"
  binary "#{appdir}/Seyal.app/Contents/MacOS/seyal-term", target: "seyal"
end''')


if __name__ == "__main__":
    main()
