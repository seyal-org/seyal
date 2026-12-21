# Homebrew release

The `seyal` cask installs `Seyal.app` and links its bundled executable as `seyal`.
The release targets Apple Silicon macOS. Linux build and test coverage is
tracked in the [platform matrix](platforms.md).

## Build and publish

The first release tag is `v2026.12.15`. Release tags use the UTC calendar date
in `vYYYY.MM.DD` format. The workflow uses the date for the app bundle, GitHub
release assets, and cask version. Cargo package versions follow their own
release schedule.

After merging the workflow, dispatch it from the default branch with a new
date-based tag. Select **Pre-release** for a tester build. The workflow creates
the tag on the selected default-branch commit, builds and publishes the app,
and updates `Casks/seyal.rb` in `seyal-org/homebrew-tap`.

```sh
gh workflow run release.yml --ref main -f tag=v2026.12.21 -f prerelease=true
```

Set the repository secret `HOMEBREW_TAP_TOKEN` to a token that can update
`seyal-org/homebrew-tap`. The workflow refuses an existing tag, creates a new
tag for the selected `main` commit after the build passes, and verifies the
release archive before publishing. The GitHub release contains
`Seyal-2026.12.15-darwin-arm64.app.zip` and `seyal.rb`, which pins the archive
by tag and SHA-256. Keep tags and published archives fixed after release.

The workflow builds the bundle with `SEYAL_BUNDLE_VERSION` set to the date, and
`scripts/bundle-mac.sh` passes it to the compiler as `SEYAL_RELEASE`. The binary's
update check compares itself with the latest release by that date, so a bundle
built without it never offers an upgrade.

## Publish the cask

The workflow copies the generated `seyal.rb` into `Casks/seyal.rb` in the
`seyal-org/homebrew-tap` repository using `HOMEBREW_TAP_TOKEN`. The tap name is
`seyal-org/tap`.
After merging, testers can use either command.

```sh
brew install --cask seyal-org/tap/seyal
```

If `seyal-org/tap` is already tapped, use the shorter command.

```sh
brew install --cask seyal
```

This release uses an ad-hoc signature and ships without Apple notarization.
Homebrew verifies the archive checksum. If macOS blocks the first launch,
open **System Settings → Privacy & Security** and choose **Open Anyway** for
Seyal after verifying that the cask points to the intended release.

Open the app with `open -a Seyal`, open a terminal pane, and verify that a
shell command prints its output. Run `seyal --ctl actions.list` and verify the
list. End the test session before uninstalling and confirm that Homebrew
removed the app and CLI symlink. For later releases, replace the cask with the
one from the new tag and verify `brew upgrade --cask seyal-org/tap/seyal`.
