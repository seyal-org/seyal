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

## Shell (slice 2)

- `site/nav.ts` is the only list of pages: title bar, footer, palette and 404 read it. Routes it names are
  built in later slices; until then they answer with the 404 page.
- `site/release-pin.ts` owns the footer's `Describes build:` value (typed, validated). Slice 6 feeds it from
  `help/release-status.md`; consumers only call `describeBuild`.
- Theme (`dark` default, `light`) and motion (`on`/`off`, follows `prefers-reduced-motion` until chosen)
  live in `localStorage` (`seyal.theme`, `seyal.motion`; the mockups' `seyal.v7.motion` is read as a
  fallback). A blocking inline head script (`site/prefs-script.ts`) sets `<html data-theme data-motion>`
  before first paint; `usePrefs()` and `MotionConfig` read the same attributes.
- The palette (Ctrl or Cmd+K, or `/` outside text fields) loads on first open. It searches a list of
  `PaletteSource`s (`components/chrome/palette-sources.ts`); today only pages, slice 7 adds a Pagefind source.

## Security policy and host files

`site/policy.ts` holds the CSP, security headers, cache rules and redirects. After `next build`,
`scripts/postbuild.mjs` (npm `postbuild`) rewrites every page with a `<meta http-equiv="Content-Security-Policy">`
whose `script-src` lists `'self'` plus the SHA-256 of each inline script Next emitted (no `unsafe-inline`; styles
are `'self'` only), writes meta-refresh stubs for `REDIRECTS`, and writes the files for `HOST_TARGET`:

| `HOST_TARGET` | Output |
|---|---|
| `generic`, `github-pages` (default) | meta CSP and redirect stubs only |
| `cloudflare`, `netlify` | `out/_headers`, `out/_redirects` |
| `vercel` | `deploy/vercel.json`; copy it to the Vercel project root as `vercel.json` (the directory Vercel treats as the project, which is `website/` after cutover) |
| `nginx` | `deploy/nginx.conf` (include in a `server` block; with `BASE_PATH` map `out/` to that path) |

Meta CSP cannot carry `frame-ancestors`, `report-uri` or `sandbox`. Header-capable hosts therefore also send
`frame-ancestors 'none'` and the page-independent directives as a header (the browser applies both policies).
GitHub Pages cannot send headers, so clickjacking protection is unavailable there; the site has no state-changing
actions. `postbuild` removes the duplicate `/404/` and `/_not-found/` exports so only `404.html` answers unknown paths (with status 404 and `noindex`). HTML cache rules are left to each host's default (revalidate); `_next/static/` is immutable.
Golden files for every format are in `tests/golden/`; change them only by running `npx vitest -u` and reviewing the diff.

### Inline styles and motion components (note for slice 4)

The policy has `style-src 'self'`, which also blocks `style="..."` attributes that arrive in the HTML markup.
Scripts may still set styles through the CSSOM (`element.style`, which is what React and Motion do after hydration),
and the CSP allows that. Decision: keep the strict policy, no `unsafe-hashes` or `unsafe-inline`. Components must
render their final, readable state from CSS classes and never depend on a server-rendered `style` attribute; values
that change at runtime are set through CSSOM or custom properties from client code. A component that needs an
initial inline style in the HTML must be changed, not the policy. The e2e CSP test must cover each new animated
island. This is recorded in `site/policy.ts` as well.

## End-to-end tests (Playwright)

```sh
SITE_URL=http://127.0.0.1:8768 npm run build   # the tests serve out/ on port 8768
npx playwright install chromium                # or: PW_CHANNEL=chrome to use an installed Chrome
npm run e2e
```

They cover theme and motion toggles, a no-flash check with all framework scripts blocked, palette keyboard use,
zero `securitypolicyviolation` events and an injected-script block, the skip link, the 404 page, target sizes at
390 px, and `@axe-core/playwright` (WCAG 2.x A/AA and 2.2 AA tags) on home and 404 in both themes at 390 and 1440 px.
This is axe plus keyboard checks only; no screen-reader qualification. CI runs them in the non-required `site-e2e` job (`.github/workflows/ci.yml`) and `make site-next-check` runs them too. Tests wait for `<html data-ready>`, which the palette provider sets once React has attached its handlers.

## Checks

```sh
npm run typecheck && npm run lint && npm test
npm run licenses:self-test && npm run licenses   # lockfile licences vs deny.toml [licenses] allow
npm run audit:prod                               # npm audit --omit=dev, high and critical (blocks CI)
npm run audit:moderate                           # moderate advisories (weekly job in ci-extended.yml, not a PR gate)
npm run size                                     # shared and per-route JS vs size-baseline.json
make site-next-check                             # from the repo root: all of the above, as CI runs them
```

The licence check also verifies that every lockfile entry has an integrity hash and resolves from
the npm registry. Exceptions that claim `optional` or `dev` are enforced against the lockfile flags.

Licence exceptions are dated entries in `scripts/npm-license-exceptions.toml` (the optional `sharp`
LGPL libvips binaries that `next` lists are covered there).

## JS size budget

`size-baseline.json` holds the limits: 143,000 B gzip of shared framework JS (raised from 140,000 in slice 2; measured 142,662). The root layout now carries `next/link` (client navigation and prefetch, about 2.8 KB), the title bar, preferences and the palette trigger. `MotionConfig` is only about 0.2 KB. Raising it again needs a PR that says why (what every route loads)
and 35,000 B gzip of route-specific JS (including inline scripts) for every route in `out/`. Measured
values for turbopack and webpack are recorded beside them. Raising either limit needs a PR that
edits the numbers and states why. Chunks loaded later (dynamic imports) do not appear in the HTML and
must be measured separately when a slice adds them (the palette chunk is about 1.5 KB gzip).

## Pinned on purpose

`eslint` 9.39.5 is a deliberate pin (npm marks it deprecated) until `eslint-config-next`,
`eslint-plugin-react` and `eslint-plugin-import` support ESLint 10. Review by 2027-03-01.
