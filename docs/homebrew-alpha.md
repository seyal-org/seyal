# Homebrew alpha release

The first cask targets Seyal Terminal on Apple Silicon, the macOS architecture
qualified in the [platform matrix](platforms.md). It installs `Seyal.app` and
links the bundled executable as `seyal`. The tap is `seyal-org/homebrew-tap`.

## Prepare the archive

On an Apple Silicon Mac with the [build prerequisites](engineering.md#reproducible-checks-macos-and-linux)
and a Developer ID Application identity, build from the release commit. Set the
alpha version to the version in `seyal-term/Cargo.toml` plus an alpha suffix.
Set `SEYAL_SIGNING_IDENTITY` to the Developer ID Application identity and
`SEYAL_NOTARY_PROFILE` to a configured `notarytool` keychain profile.

```sh
set -eu
version=0.1.0-alpha.1
make bundle
app=target/Seyal.app
test "$(lipo -archs "$app/Contents/MacOS/seyal-term")" = arm64
codesign --force --options runtime --timestamp --sign "$SEYAL_SIGNING_IDENTITY" "$app"
codesign --verify --strict "$app"

mkdir -p dist
archive="dist/Seyal-$version-darwin-arm64.app.zip"
test ! -e "$archive"
submission=$(mktemp -d)
trap 'rm -rf "$submission"' EXIT
ditto -c -k --keepParent "$app" "$submission/Seyal.zip"
xcrun notarytool submit "$submission/Seyal.zip" --keychain-profile "$SEYAL_NOTARY_PROFILE" --wait
xcrun stapler staple "$app"
xcrun stapler validate "$app"
spctl --assess --type execute --verbose "$app"
ditto -c -k --keepParent "$app" "$archive"
python3 -I scripts/homebrew-alpha.py "$archive" > dist/seyal-alpha.rb
```

Extract the final zip with `ditto -x -k` into a fresh directory and repeat the
signature, staple, and Gatekeeper checks on the extracted app.

## Publish and verify

1. A maintainer creates GitHub prerelease `v0.1.0-alpha.1` from the release
   commit and uploads the final archive with its generated filename. Use the
   matching tag and filename for subsequent builds.
2. In a checkout of the tap, place `dist/seyal-alpha.rb` from the release
   build at `Casks/seyal-alpha.rb`. Test from the local tap checkout on a
   clean Apple Silicon macOS account before merging the cask.

   ```sh
   brew fetch --cask seyal-org/tap/seyal-alpha
   brew install --cask seyal-org/tap/seyal-alpha
   command -v seyal
   open -a Seyal
   ```

3. Open a terminal pane, run `printf 'seyal alpha smoke\n'` at the shell,
   and verify the output. Run `seyal --ctl actions.list` and verify the list.
   End the alpha test session before running
   `brew uninstall --cask seyal-org/tap/seyal-alpha`. Confirm the app and CLI
   symlink are gone.
4. Once the cask is merged, testers can install with
   `brew install --cask seyal-org/tap/seyal-alpha`. For each new alpha,
   publish a new tag and archive, regenerate the cask, and verify
   `brew upgrade --cask seyal-org/tap/seyal-alpha` from the previous build.
