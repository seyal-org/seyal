#!/bin/sh
# Runs a command with Zig 0.15.2 on PATH and the engine source prepared. Uses the zig already on PATH if it is
# that exact version; otherwise installs one inside the repo (.tools/), checked
# against the official checksum. Nothing is installed system-wide.
set -eu
cd "$(dirname "$0")/.."
VERSION=0.15.2

# The engine source with Seyal's patches (see engine-patches/). A GHOSTTY_SOURCE_DIR set by the
# caller replaces it, patches included.
[ -n "${GHOSTTY_SOURCE_DIR:-}" ] || sh scripts/engine-source.sh

# Zig 0.15.2 cannot link against the macOS SDK that ships with Xcode or the
# Command Line Tools 26.4 and later (ziglang/zig#31658): its .tbd files list only
# arm64e-macos where Zig needs arm64-macos. Say so up front.
if [ "$(uname -s)" = Darwin ]; then
    sdk=$(xcrun --show-sdk-version 2>/dev/null || true)
    case "$sdk" in
        26.[4-9]* | 26.[1-9][0-9]* | 2[7-9]* | [3-9][0-9]*)
            cat >&2 <<MSG
==> warning: the active macOS SDK is $sdk. Zig $VERSION fails to link against SDK 26.4
    and later with "undefined symbol: _abort / __availability_version_check",
    because the SDK's .tbd files list arm64e-macos but not arm64-macos.
    If the build fails that way, use Xcode or Command Line Tools 26.3 or older:
      DEVELOPER_DIR=/Applications/Xcode_26.3.app/Contents/Developer make run
    or a patched copy of the SDK: docs/engineering.md, "macOS SDK 26.4+ and Zig 0.15.2".
    See https://codeberg.org/ziglang/zig/issues/31658
MSG
            ;;
    esac
fi

if command -v zig >/dev/null 2>&1 && [ "$(zig version)" = "$VERSION" ]; then
    exec "$@"
fi

case "$(uname -s)" in Darwin) os=macos ;; Linux) os=linux ;; *) echo "unsupported OS: $(uname -s)" >&2; exit 1 ;; esac
case "$(uname -m)" in arm64 | aarch64) arch=aarch64 ;; x86_64 | amd64) arch=x86_64 ;; *) echo "unsupported CPU: $(uname -m)" >&2; exit 1 ;; esac
name="zig-$arch-$os-$VERSION"
case "$arch-$os" in
    aarch64-macos) sum=3cc2bab367e185cdfb27501c4b30b1b0653c28d9f73df8dc91488e66ece5fa6b ;;
    x86_64-macos) sum=375b6909fc1495d16fc2c7db9538f707456bfc3373b14ee83fdd3e22b3d43f7f ;;
    aarch64-linux) sum=958ed7d1e00d0ea76590d27666efbf7a932281b3d7ba0c6b01b0ff26498f667f ;;
    x86_64-linux) sum=02aa270f183da276e5b5920b1dac44a63f1a49e55050ebde3aecc9eb82f93239 ;;
esac

# An existing install is used only if this script installed it from the pinned archive (the
# checksum it verified is recorded next to it). The binary is never run to find out: a planted
# one would run. Anything else is replaced.
if [ -x ".tools/$name/zig" ]; then
    if [ "$(cat ".tools/$name/.archive-sha256" 2>/dev/null || true)" != "$sum" ]; then
        echo "==> .tools/$name was not installed from the pinned Zig $VERSION archive; reinstalling" >&2
        rm -rf ".tools/$name"
    fi
fi

if [ ! -x ".tools/$name/zig" ]; then
    echo "==> installing Zig $VERSION into .tools/ (one time)" >&2
    mkdir -p .tools
    archive=".tools/$name.tar.xz"
    curl -fL --retry 5 --retry-all-errors --progress-bar -o "$archive" "https://ziglang.org/download/$VERSION/$name.tar.xz"
    if command -v shasum >/dev/null 2>&1; then got=$(shasum -a 256 "$archive" | cut -d' ' -f1); else got=$(sha256sum "$archive" | cut -d' ' -f1); fi
    if [ "$got" != "$sum" ]; then
        echo "checksum mismatch for $archive (got $got); not using it" >&2
        rm -f "$archive"
        exit 1
    fi
    tar -xf "$archive" -C .tools
    printf '%s\n' "$sum" > ".tools/$name/.archive-sha256"
    rm -f "$archive"
fi
PATH="$PWD/.tools/$name:$PATH"
export PATH
exec "$@"
