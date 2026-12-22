# Seyal website (Next.js migration scaffold)

This directory is the start of the website rebuild. It is **not deployed**: the live site is still
the Astro/Starlight app in `website/`, and CI only builds this one (job `docs`). The documentation
sources stay in `website/src/content/docs/`. Nothing here is customer documentation yet.

Next.js 16.5.3 (App Router, static export), React 19, TypeScript strict, plain CSS tokens from
`docs/design/design-system.md` (dark default, light via `data-theme="light"`). During the migration this
directory keeps its own `package-lock.json`; at cutover it moves up and becomes the single lockfile.
Telemetry is off (`NEXT_TELEMETRY_DISABLED=1` in every script and CI step).

## Run, build, preview

Node.js 22.23.4 or newer (`.nvmrc` is 24).

```sh
cd website/next
npm ci
npm run dev                       # http://127.0.0.1:8766
SITE_URL=http://127.0.0.1:8767 npm run build   # writes out/
npm run preview                   # serves out/ at http://127.0.0.1:8767
```

Configuration (build-time, validated in `src/lib/env.ts`): `SITE_URL` (absolute origin, **required**
for a production build), `BASE_PATH` (`''` or e.g. `/seyal`), `HOST_TARGET` (`generic` default).

## Checks

```sh
npm run typecheck && npm run lint && npm test
npm run licenses:self-test && npm run licenses   # lockfile licences vs deny.toml [licenses] allow
npm run audit:prod                               # npm audit --omit=dev --audit-level=moderate
npm run size                                     # home first-load JS vs size-baseline.json
```

Licence exceptions are dated entries in `scripts/npm-license-exceptions.toml` (the optional `sharp`
LGPL libvips binaries that `next` lists are covered there). Re-record the size baseline with
`npm run size:record` only in a PR that explains the change.
