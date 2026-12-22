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

## Home hero (slice 3)

`components/scenes/Hero.tsx` is a Server Component: the h1, the sentence under it, both buttons, the status line, the
two caption lines and the list of names are plain HTML. The word in the terminal window is CSS generated content
(`.staticWord`) until the WebGL layer has drawn its first frame, so no-JS visitors, crawlers and agents see everything.
The copy says "native terminal", not "fast": the plan requires an adjective like that to link a measurement
(`docs/baseline-perf.md`), and no such page exists on this site yet. Add "fast" back only with that link in the same element.

- **Island.** `scenes/cellfield/CellField.tsx` (client) waits for idle time (2 s timeout), for the hero to be on screen and for
  the tab to be visible, then `import()`s `renderer.ts` (about 6.5 KB gzip, its own chunk) and the names data.
  Without `WebGL2RenderingContext`, or if the chunk or the context fails, the static word stays. `webglcontextlost` returns to it.
- **Renderer.** `CellFieldRenderer` is framework free: glyph atlas drawn per grapheme cluster (`Intl.Segmenter`), a CPU cell
  buffer uploaded as three small textures, one full-screen triangle and a fragment shader (the same approach as the v7
  mockup, not instanced quads). The word is a 900-weight mask sampled per cell. Cells are 13 px (10 px at 820 px and below);
  DPR is capped at 2 (1.5 on coarse pointers). Pure parts (`mask.ts`, `atlas.ts`, `scene.ts`, `decide.ts`) are unit tested.
- **Frames.** Only the 3.2 s intro, a pointer moving to another cell, and a resize draw. At idle no `requestAnimationFrame`
  is pending (the v7 cursor blink was dropped for this). Offscreen: nothing is drawn. Motion off (toggle or OS) draws the final
  frame once and ignores the pointer; switching it on at runtime enables the shimmer without a reload.
- **Terminal colours.** The window keeps the Graphite terminal palette in both page themes (a real terminal keeps its own colours).
  The light page theme only changes what surrounds it. This is a decision for review; `palette.ts` is the one place to change it.
- **Failure handling.** A failed start disposes everything it created (observers, listeners, textures, program, and the GL
  context itself) and the static word stays. The same happens if a later layout fails: atlas larger than the GPU's
  `MAX_TEXTURE_SIZE` (or 2048), no 2d canvas. A lost context is not restored (the event is not cancelled): the static word
  takes over. A change of device pixel ratio (`resolution` media query) rebuilds the canvas; scrolling hides the tooltip.
  Names whose glyphs this machine lacks (the missing-glyph box, or nothing) are left out of the drawing by
  `isMissingGlyph` in `atlas.ts` and stay in the list. Forced colours: the canvas is hidden and the word is plain text.
- **Names.** `site/langs.ts` is the only data (typed, 64 entries; the zod schema in `site/langs-schema.ts` runs when the page is
  built and in the unit tests, and is not shipped to the browser). The hero shows one `<details>` list with `lang` on every
  name and `dir="rtl"` for right-to-left scripts. It replaces the mockup's visually hidden list.
- **Brand assets** come from `scripts/make-icon.py` (repo root) and `scripts/make-wordmark.mjs`; see `ASSETS.md`.
- **Checks specific to this slice** (`e2e/hero.spec.ts`): no-JS content, non-blank canvas pixels, h1 is the largest contentful
  paint, zero rAF and zero draws over 3 s at idle, context loss, missing WebGL2, motion off, pointer tooltip, resize, keyboard,
  axe with the canvas live in both themes at two widths. Headless Chromium uses SwiftShader (software GL): no hardware-GPU
  claim is made.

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

## Analytics and privacy (slice 9)

Off by default, and absent from the default build: `next.config.ts` swaps `AnalyticsTrigger.tsx` for an empty server module
(`AnalyticsTrigger.off.ts`) unless `ANALYTICS_PROVIDER` is set, so no analytics code is in any bundle or page (e2e scans `out/` to prove it).
With a provider set the shared bundle carries the trigger (+231 B gzip over the default build), which at idle time (or the first press or key)
loads the runtime (`site/analytics/boot.ts`, its own 3.5 KB chunk). The trigger captures the landing address and referrer when it mounts, so the
first pageview is right even if the visitor moves on before the runtime arrives. An event that happens before the runtime has loaded is not counted.

- **Build env** (zod, `site/analytics/config.ts`): `ANALYTICS_PROVIDER` = `none` (default) | `console` (prints events, sends
  nothing; tests and local review) | `plausible`; `ANALYTICS_DOMAIN` (required for plausible); `ANALYTICS_ENDPOINT` (https, default
  `https://plausible.io/api/event`, set it to use a proxy); `ANALYTICS_WEB_VITALS_SAMPLE` (0 to 1, default 0.25). `next dev` is always off.
  A plausible build counts only on the host of `SITE_URL`: previews and localhost copies send nothing.
- **One `track()`** (`track.ts`). Events and props are the registry in `events.ts` (plain data, so the runtime chunk stays small;
  `events-zod.ts` derives zod schemas and a test checks both validators agree). Unknown props are dropped, a bad value drops the event.
  Only origin and path are sent (no query, fragment or credentials); the referrer is reduced to its origin on the landing pageview.
  `web_vitals` and `section_reached` are sent with `interactive: false` so they do not affect bounce rate.
- **Wiring is by markup**, so pages never import analytics: `data-evt="<event>" data-evt-<prop>="<value>"` on the element
  (clicks; `language_hover` on pointer or focus, once per page view), `[data-section="id"]` for `section_reached` (once per page view),
  github.com links (automatic), and `document.dispatchEvent(new CustomEvent('seyal:evt', {detail:{name}}))` (the search dialog does this).
- **Wired today**: `pageview`, `docs_search_open`, `outbound_github_click`, `web_vitals`, `language_hover` (the hero's names list).
  **Planned** (registry `status: 'planned'`, not listed on the privacy page until wired): `download_click`, `copy_install_command`
  (only where a release allows install commands), `section_reached`, `demo_replay`. The slice that adds each page adds its attributes and flips the
  status in `events.ts` in the same PR.
- **Renamed from plan section 5**: `install_copy` is `copy_install_command`, `docs_search` is `docs_search_open` (no result or length
  props: nothing about the query), `section_view` is `section_reached`, `lang_hover` is `language_hover`, `outbound_click` is
  `outbound_github_click`, `web_vital` is `web_vitals` (LCP, CLS, INP; no FCP or TTFB, no route prop). Not built: `copy_markdown`,
  `copy_for_agent`, `pref_change`, `not_found`.
- **Opt-out**: Global Privacy Control, Do Not Track, and the "Don't count my visits" switch on `/privacy/` (`seyal.analytics=off`, a
  preference; the key exists only while the switch is on) are read before every send. No cookies, `credentials: 'omit'`. The page lists
  all three storage keys.
- **Plausible** (verified 2026-12-22): Events API https://plausible.io/docs/events-api (`POST /api/event`, body `{name, url, domain,
  referrer, props, interactive}`, `text/plain` or JSON, 202 even for dropped events), props limits https://plausible.io/docs/custom-props/introduction,
  proxying https://plausible.io/docs/proxy/introduction (a proxy must forward the visitor IP in `X-Forwarded-For`), hosting and retention
  https://plausible.io/data-policy. Each event name must be created as a goal in the provider dashboard. Not verified: the live endpoint's CORS answer
  to this exact request (the tests use a mock).
- **CSP**: `connect-src` carries the endpoint origin only when configured (meta policy and the header policy of all host formats).
- **/privacy/** is generated from the registry (wired events) and the build config (`site/analytics/privacy.ts`). `PRIVACY_LAST_UPDATED` is set by hand
  when the page's facts change (git dates are unreliable in the shallow clones CI builds from).
- **e2e** needs two extra builds: `npm run e2e:variants` (writes `out-console/`, `out-plausible/`), then the default build; `make site-next-check` does it.

## JS size budget

`size-baseline.json` holds the limits: 143,000 B gzip of shared framework JS (raised from 140,000 in slice 2; measured 142,662). The root layout now carries `next/link` (client navigation and prefetch, about 2.8 KB), the title bar, preferences and the palette trigger. `MotionConfig` is only about 0.2 KB. Raising it again needs a PR that says why (what every route loads)
and 35,000 B gzip of route-specific JS (including inline scripts) for every route in `out/`. Measured
values for turbopack and webpack are recorded beside them. Raising either limit needs a PR that
edits the numbers and states why. Chunks loaded later (dynamic imports) do not appear in the HTML. `npm run size` finds them as the files in
`out/_next/static/chunks/` that no page references (legacy `noModule` polyfills excluded) and caps each one at
`limits.lazyChunkCapGz` (35,000 B gzip) and compared with the recorded sizes (largest to largest, +10 percent; re-record with `npm run size:record` in the PR that grows one). Today: the hero renderer 7.4 KB, the names data 1.7 KB, the palette 1.5 KB and one 3.5 KB chunk.

## Pinned on purpose

`eslint` 9.39.5 is a deliberate pin (npm marks it deprecated) until `eslint-config-next`,
`eslint-plugin-react` and `eslint-plugin-import` support ESLint 10. Review by 2027-03-01.
