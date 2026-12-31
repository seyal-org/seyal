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

On builds with channel isolation, the beta installs `Seyal Beta.app` and the `seyal-beta`
command. Earlier betas installed `Seyal.app` and `seyal` using the same paths as production.
See the [side-by-side install guide](../website/src/content/docs/start/install.md#run-channels-side-by-side) before upgrading one of those builds.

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

Each release ZIP contains one app: `Seyal Beta.app` for isolated betas, and `Seyal.app` for stable and alpha. Every release includes `SHA256SUMS`. The beta and stable releases also include the generated cask file. Publishing runs in the `release` environment, so it waits for approval when that environment requires a reviewer. The workflow updates the public tap cask only after the release is created. Alpha releases contain only the ZIP and checksum and do not update a tap.

The release workflow builds the Apple Silicon app. Linux build and test coverage is tracked in the [platform matrix](platforms.md).

New releases produced by the protected release workflow are Developer ID signed and notarized before publication. Earlier betas may be ad-hoc signed and unnotarized; consult each release’s notes. Stable publication remains subject to the provenance, SBOM, and verification gates in issue #26.

For releases produced with the enhanced verification pipeline, beta and stable releases also
include `RELEASE-VERIFICATION.json`: the exact release commit and ZIP digest, build-tool
versions, Apple's notarization submission ID, and results of the signature, ticket and
Gatekeeper checks on the re-extracted ZIP. Earlier releases do not have this receipt.
It is an audit record, not a cryptographic build attestation; issue #26 also tracks signed
provenance and independent installation qualification.

### Verify public release evidence

A public beta or stable release produced by the attestation-enabled pipeline includes
`SBOM.cdx.json`, `THIRD_PARTY_NOTICES.txt`, and `PROVENANCE.sigstore.json` alongside
the signed ZIP, checksum, and release verification receipt. The SBOM is a platform-filtered
Cargo dependency inventory plus the pinned native engine and build tools; it is not a
claim that every listed component appears in the final executable. The GitHub-hosted
attestation job binds the exact ZIP, SBOM, notices and receipt bytes to the release workflow
and source commit. It does not claim SLSA Build Level 3.

From a directory containing the files downloaded from the official release page,
with a current authenticated GitHub CLI, substitute the release tag and ZIP name:

```sh
(
set -eu
tag=v0.0.0-beta.0 # example only; replace with the actual published tag
zip="Seyal-${tag#v}-darwin-arm64.app.zip"
commit=$(gh api "repos/seyal-org/seyal/commits/$tag" --jq .sha)
ref=refs/heads/main # v1.0.0 was built from refs/heads/release/v1.0.0
[ "$tag" != v1.0.0 ] || ref=refs/heads/release/v1.0.0
printf '%s\n' "$commit" | grep -Eq '^[0-9a-f]{40}$'
shasum -a 256 -c SHA256SUMS
for f in "$zip" SBOM.cdx.json THIRD_PARTY_NOTICES.txt RELEASE-VERIFICATION.json; do
  gh attestation verify "$f" --repo seyal-org/seyal --bundle PROVENANCE.sigstore.json \
    --signer-workflow seyal-org/seyal/.github/workflows/release.yml \
    --source-digest "$commit" --source-ref "$ref" --deny-self-hosted-runners
done
)
```

Do not install an archive if verification fails. Earlier releases without these files
cannot be retrospectively claimed to carry this evidence. For macOS install/upgrade and
Gatekeeper qualification, follow the [release verification checklist](qualification/release-verification.md).
