#!/bin/sh
# Runs the visual-regression suite inside the pinned Playwright container, against the default build in out/.
# Usage: npm run build (SITE_URL=http://127.0.0.1:8768) && npm run e2e:visual:docker [-- --update-snapshots]
# The image tag must match the @playwright/test version in package.json (a test below enforces it); the digest pins the bytes.
# Platform linux/amd64 matches the ubuntu-latest CI runners; on Apple silicon it runs emulated and is slower.
set -eu
cd "$(dirname "$0")/.."
IMAGE='mcr.microsoft.com/playwright:v1.66.1-noble@sha256:6e51ecafc37cbc4a35e851b5610767561f89e7f0de7d2e91032b74a24f854199'
[ -f out/index.html ] || { echo 'out/ is empty: build first' >&2; exit 2; }
exec docker run --rm --ipc=host --platform linux/amd64 \
  -v "$PWD":/work -w /work \
  -e CI="${CI:-}" -e E2E_PORT="${E2E_PORT:-8716}" \
  "$IMAGE" npx playwright test --config playwright.visual.config.ts "$@"
