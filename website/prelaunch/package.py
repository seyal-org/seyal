"""Create the Cloudflare upload ZIP from explicit public files."""

import argparse
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

PRELAUNCH = Path(__file__).resolve().parent
WEBSITE = PRELAUNCH.parent
UPLOAD = {
    "index.html": PRELAUNCH / "index.html",
    "404.html": PRELAUNCH / "404.html",
    "site.css": PRELAUNCH / "site.css",
    "robots.txt": PRELAUNCH / "robots.txt",
    "sitemap.xml": PRELAUNCH / "sitemap.xml",
    "_headers": PRELAUNCH / "_headers",
    "icon.svg": WEBSITE / "public/icon.svg",
    "og.png": WEBSITE / "public/og/default.png",
    "workspace.webp": WEBSITE / "public/images/app/activity-sidebar-1280.webp",
}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="Path for the new upload ZIP")
    args = parser.parse_args()
    files = {name: source.read_bytes() for name, source in UPLOAD.items()}
    with ZipFile(args.output, mode="x", compression=ZIP_DEFLATED) as archive:
        for name, contents in files.items():
            archive.writestr(name, contents)


if __name__ == "__main__":
    main()
