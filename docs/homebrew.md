# Homebrew release

The `seyal` cask installs `Seyal.app` and links its bundled executable as `seyal`.
The release targets Apple Silicon macOS. Linux build and test coverage is
tracked in the [platform matrix](platforms.md).

## Build and publish

The first release tag is `v2026.12.15`. Release tags use the UTC calendar date
in `vYYYY.MM.DD` format. The workflow uses the date for the app bundle, GitHub
release assets, and cask version. Cargo package versions follow their own
release schedule.

Configure the `macos-release` GitHub Actions environment for the default
branch. Set these environment credentials and variables.

| Kind | Name | Value |
| --- | --- | --- |
| Secret | `APPLE_CERTIFICATE_P12` | Base64-encoded Developer ID Application certificate and private key exported as a PKCS#12 file |
| Secret | `APPLE_CERTIFICATE_PASSWORD` | PKCS#12 export password |
| Secret | `APPLE_ID` | Apple account used for notarization |
| Secret | `APPLE_APP_PASSWORD` | App-specific password for that account |
| Variable | `APPLE_SIGNING_IDENTITY` | Full Developer ID Application identity name |
| Variable | `APPLE_TEAM_ID` | Apple Developer Team ID |

After merging the workflow, a maintainer tags the intended commit on the
default branch and dispatches the workflow from that branch.

```sh
git tag -a v2026.12.15 -m 'Seyal 2026.12.15' RELEASE_COMMIT_SHA
git push origin refs/tags/v2026.12.15
gh workflow run release.yml --ref main -f tag=v2026.12.15
```

The workflow builds the tagged commit, signs and notarizes the app, and verifies
the extracted release archive before publishing. The GitHub release contains
`Seyal-2026.12.15-darwin-arm64.app.zip` and `seyal.rb`, which pins the archive
by tag and SHA-256. Keep tags and published archives fixed after release.

## Publish the cask

Copy the release's `seyal.rb` to `Casks/seyal.rb` in the
`seyal-org/homebrew-tap` repository. The tap name is `seyal-org/tap`.
Test the cask from a tap checkout on Apple Silicon macOS before merging.
After merging, testers can use either command.

```sh
brew install --cask seyal-org/tap/seyal
# With seyal-org/tap already tapped:
brew install --cask seyal
```

Open the app with `open -a Seyal`, open a terminal pane, and verify that a
shell command prints its output. Run `seyal --ctl actions.list` and verify the
list. End the test session before uninstalling and confirm that Homebrew
removed the app and CLI symlink. For later releases, replace the cask with the
one from the new tag and verify `brew upgrade --cask seyal-org/tap/seyal`.
