#!/bin/bash
# Verify a portable GitHub provenance bundle against trusted workflow context.
# Never derive expected signer, source or artifact names from a downloaded receipt.
set -euo pipefail
: "${GITHUB_REPOSITORY:?missing repository}"
: "${GITHUB_SHA:?missing source commit}"
: "${GITHUB_REF:?missing source ref}"
: "${RELEASE_VERSION:?missing release version}"
directory=${1:?missing artifact directory}
mode=${2:-release}
case "$mode" in
  release) workflow=release.yml ;;
  fixture)
    workflow=release-attestation-test.yml
    test "$GITHUB_WORKFLOW_REF" = "$GITHUB_REPOSITORY/.github/workflows/$workflow@$GITHUB_REF"
    ;;
  *) echo "Unknown attestation verification mode" >&2; exit 2 ;;
esac
bundle="$directory/PROVENANCE.sigstore.json"
test -s "$bundle"
for file in "Seyal-$RELEASE_VERSION-darwin-arm64.app.zip" SBOM.cdx.json THIRD_PARTY_NOTICES.txt RELEASE-VERIFICATION.json; do
  test -s "$directory/$file"
  gh attestation verify "$directory/$file" --bundle "$bundle" --repo "$GITHUB_REPOSITORY" \
    --signer-workflow "$GITHUB_REPOSITORY/.github/workflows/$workflow" \
    --source-digest "$GITHUB_SHA" --source-ref "$GITHUB_REF" --deny-self-hosted-runners
done
