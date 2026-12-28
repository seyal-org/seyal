# Seyal release channels

Seyal distributes the app as an app-only ZIP for people who prefer direct downloads. Homebrew is available for public beta and stable releases.

## Alpha: contributors

Alpha is a contributor-only draft release. It is not published to a Homebrew tap. Contributors with write access to `seyal-org/seyal` can download the app ZIP and checksum from the draft release page.

1. Download `Seyal-YYYY.MM.DD-darwin-arm64.app.zip` and `SHA256SUMS`.
2. Verify the archive with `shasum -a 256 -c SHA256SUMS`.
3. Extract `Seyal.app` and move it to `/Applications`.

Alpha tags use `vYYYY.MM.DD`. Dispatch from `main` with `channel=alpha`.

```sh
gh workflow run release.yml --ref main -f channel=alpha -f tag=v2026.12.21
```

## Beta: public testers

Beta releases are public GitHub prereleases and update only the `seyal@beta` cask. Download the app-only ZIP from the prerelease, or install with:

```sh
brew install --cask seyal-org/tap/seyal@beta
```

To upgrade:

```sh
brew upgrade --cask seyal-org/tap/seyal@beta
```

Beta tags use SemVer prereleases such as `v0.1.0-beta.1`. Dispatch from `main` with `channel=beta`.

```sh
gh workflow run release.yml --ref main -f channel=beta -f tag=v0.1.0-beta.1
```

## Stable: production

Stable releases and bug fixes are public GitHub releases and update only the `seyal` cask. Bug fixes increment the SemVer patch version, for example `v0.1.1`.

```sh
brew install --cask seyal-org/tap/seyal
brew upgrade --cask seyal-org/tap/seyal
```

Stable tags use SemVer without a prerelease suffix, such as `v0.1.0`. Dispatch from `main` with `channel=stable`.

```sh
gh workflow run release.yml --ref main -f channel=stable -f tag=v0.1.0
```

## Release artifacts

Each release ZIP contains only `Seyal.app`, with no source checkout or repository files. Every release includes `SHA256SUMS`. The beta and stable releases also include the generated cask file. Publishing runs in the `release` environment, so it waits for approval when that environment requires a reviewer. The workflow updates the public tap cask only after the release is created. Alpha releases contain only the ZIP and checksum and do not update a tap.

The release workflow builds the Apple Silicon app. Linux build and test coverage is tracked in the [platform matrix](platforms.md).

New releases produced by the protected release workflow are Developer ID signed and notarized before publication. Earlier betas may be ad-hoc signed and unnotarized; consult each release’s notes. Stable publication remains subject to the provenance, SBOM, and verification gates in issue #26.

For releases produced with the enhanced verification pipeline, beta and stable releases also
include `RELEASE-VERIFICATION.json`: the exact release commit and ZIP digest, build-tool
versions, Apple's notarization submission ID, and results of the signature, ticket and
Gatekeeper checks on the re-extracted ZIP. Earlier releases do not have this receipt.
It is an audit record, not a cryptographic build attestation; issue #26 also tracks signed
provenance and independent installation qualification.
