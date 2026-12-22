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

## Docs and blog (slice 7)

- **Source.** Docs are only `website/src/content/docs/**/*.md`; blog posts are `website/src/content/blog/YYYY-MM-DD-slug.md`. Nothing is copied. `site/docs-content.ts` and `site/blog-content.ts` load them with strict zod schemas (`site/docs-schema.ts`, `site/blog-schema.ts`): an unknown key, a too-short description, a missing `sources` file or a draft flag set wrongly fails the build. Drafts never reach pages, the sitemap or feeds.
- **Sidebar.** `site/docs-nav.ts` equals the Starlight sidebar (groups and order). A test fails when a file is missing from it or an entry has no file.
- **Pipeline.** `site/markdown.ts` (unified, remark-gfm, remark-directive, rehype-raw, rehype-slug, rehype-autolink-headings, Shiki). Starlight asides become `<aside class="callout" role="note">`; heading ids equal Starlight's (a test compares them with a scratch Astro build: `ASTRO_DIST=<dir> npx vitest run`, or `website/dist` after `make docs-check`). Code uses classes, never `style` attributes.
- **Why pre-rendered.** `npm run render` (run by `prebuild` and `predev`) writes `.content/*.json`; pages only read them. Bundling the unified/Shiki toolchain into the Next graph added 0.45 KB gz to the browser runtime of every route.
- **Routes.** `/docs/<path>/`, `/blog/`, `/blog/<slug>/`, `/blog/feed.xml`. Legacy Starlight URLs redirect from `site/legacy-redirects.ts` (derived from the sidebar) through `site/policy.ts` to every host emitter and the meta-refresh stubs.
- **Postbuild.** Copies `website/public/images` to `out/images`, writes `/raw/<path>.md` twins (same bytes as the old route; the only difference is the base-path prefix), then builds the Pagefind index. Search loads `/pagefind/pagefind.js` on the first typed query only. The page CSP allows `'wasm-unsafe-eval'` for Pagefind's WebAssembly (no eval, no inline script).
- **Link check.** `node scripts/check-site-links.mjs --dir website/next/out --base "" --pending ...` (`--pending` lists routes later slices still build).
- **Feeds.** Atom at `/blog/feed.xml`, aliased at `/feed.xml`. Entry ids and links are built from `SITE_URL` + `BASE_PATH`, so changing the host or domain changes them.
- **Redirect stubs** keep a `#fragment` through one inline script allowed by its hash in the stub's own policy; with JavaScript off the meta refresh still lands on the page, without the fragment.
- **Outside a git checkout** (a source tarball) set `SEYAL_REPO_ROOT` to the repository root; without git history only "last updated" dates are left out.
- **Sidebar on phones** is a CSS-only disclosure (closed from the first byte, so no layout shift; the e2e test caps CLS at 0.02).
- `next dev` does not serve `/images/`, `/raw/` or `/pagefind/`; use `npm run build && npm run preview`.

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
edits the numbers and states why. Chunks loaded later (dynamic imports) do not appear in the HTML. `npm run size` finds them as the files in
`out/_next/static/chunks/` that no page references (legacy `noModule` polyfills excluded) and caps each one at
`limits.lazyChunkCapGz` (35,000 B gzip) and compared with the recorded sizes (largest to largest, +10 percent; re-record with `npm run size:record` in the PR that grows one). Today: the hero renderer 7.4 KB, the names data 1.7 KB, the palette 1.5 KB and one 3.5 KB chunk.

## Pinned on purpose

`eslint` 9.39.5 is a deliberate pin (npm marks it deprecated) until `eslint-config-next`,
`eslint-plugin-react` and `eslint-plugin-import` support ESLint 10. Review by 2027-03-01.
