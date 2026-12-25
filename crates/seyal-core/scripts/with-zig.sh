#!/bin/sh
# Runs a command with Zig 0.17.1 on PATH and the terminal engine built. Uses the zig already on
# PATH if it is that exact version; otherwise installs one inside the repo (.tools/), checked
# against a pinned checksum. Nothing is installed system-wide.
set -eu
cd "$(dirname "$0")/.."
VERSION=0.17.1

# The engine Seyal links (see engine-pin/). A GHOSTTY_DIR set by the caller replaces it.
engine() { [ -n "${GHOSTTY_DIR:-}" ] || sh scripts/engine-source.sh >/dev/null; }

if command -v zig >/dev/null 2>&1 && [ "$(zig version)" = "$VERSION" ]; then
    engine
    exec "$@"
fi

case "$(uname -s)" in Darwin) os=macos ;; Linux) os=linux ;; *) echo "unsupported OS: $(uname -s)" >&2; exit 1 ;; esac
case "$(uname -m)" in arm64 | aarch64) arch=aarch64 ;; x86_64 | amd64) arch=x86_64 ;; *) echo "unsupported CPU: $(uname -m)" >&2; exit 1 ;; esac
name="zig-$arch-$os-$VERSION"
# Zig's own binaries, from the `ziglang` $VERSION wheels on PyPI. A wheel is
# a zip archive; these are the SHA-256 sums PyPI lists for them.
base=https://files.pythonhosted.org/packages
case "$arch-$os" in
    aarch64-macos) sum=09953b6af7f64168b915180a42774f520f92d86ef6331b28e33915c7e1f0bb23
        path=ea/e1/4a9a97324fcf2d292c14a2e0121ea0df86c01d0c307ea24fa35aebaccd15/ziglang-0.17.1-py3-none-macosx_13_0_arm64.whl ;;
    x86_64-macos) sum=4e0b4b9c02b8d0d220e9948010f860b62ff11d96abb39762eca5fa2ef3f7bc97
        path=17/f6/f4dfc8cf0e510980fda251a8edf99823b9446f5d7a2a6a24801e55e09c28/ziglang-0.17.1-py3-none-macosx_13_0_x86_64.whl ;;
    aarch64-linux) sum=b7c5f02fccd40f89b999ee16a1f5ddced56e6182370f8affe494bcf8a28cf07e
        path=91/72/bb7c4f098ba3e535fa2ebefd9f26327ba63fb0672562959255cb5dd37aff/ziglang-0.17.1-py3-none-manylinux_2_17_aarch64.manylinux2014_aarch64.musllinux_1_1_aarch64.whl ;;
    x86_64-linux) sum=ea6cc5d87b033cf0aedfbc8f9549a908cae6c50ac31f1698188fa48a74524b54
        path=59/e3/2a34676370a11c36b7cd04ffb2439c1089c0530cf4b01408c77cf7f8d9c3/ziglang-0.17.1-py3-none-manylinux_2_12_x86_64.manylinux2010_x86_64.musllinux_1_1_x86_64.whl ;;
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
    new=$(mktemp -d "$PWD/.tools/zig.XXXXXX")
    trap 'rm -rf "$new"' EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    curl -fL --retry 5 --retry-all-errors --progress-bar -o "$new/zig.whl" "$base/$path"
    if command -v shasum >/dev/null 2>&1; then got=$(shasum -a 256 "$new/zig.whl" | cut -d' ' -f1); else got=$(sha256sum "$new/zig.whl" | cut -d' ' -f1); fi
    if [ "$got" != "$sum" ]; then
        echo "checksum mismatch for $base/$path (got $got); not using it" >&2
        exit 1
    fi
    python3 -I -m zipfile -e "$new/zig.whl" "$new/wheel"
    chmod 755 "$new/wheel/ziglang/zig"
    printf '%s\n' "$sum" > "$new/wheel/ziglang/.archive-sha256"
    rm -rf ".tools/$name"
    mv "$new/wheel/ziglang" ".tools/$name"
    rm -rf "$new"
    trap - EXIT INT TERM
fi
PATH="$PWD/.tools/$name:$PATH"
export PATH
engine
exec "$@"
