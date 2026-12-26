# Seyal website

The Seyal website and customer documentation: Next.js 16.5.3 (App Router, static export), React 19, TypeScript strict,
plain CSS tokens from `docs/design/design-system.md` (dark default, light via `data-theme="light"`). It replaced the
Astro/Starlight site (the cutover commit). The documentation sources stay in `src/content/docs/` and are the only copy;
the app reads them at build time. Single lockfile `package-lock.json`. Telemetry is off (`NEXT_TELEMETRY_DISABLED=1` in
every script and CI step). Launch steps and host setup are in [LAUNCH.md](LAUNCH.md).

Checks from the repository root: `make docs-check` (the whole static gate, required CI job `docs`), `make site-blog-check`
(the same with the blog on), `make site-e2e` (browsers) and `make site-quality` (Lighthouse, WebKit and Firefox smoke, visual
regression). Deployment: `.github/workflows/pages.yml` (see Hosting below).

## Feature switches

`site/flags.ts`. `BLOG_ENABLED` (default off): the blog is out of the launch. Off, the build has no `/blog/` routes and no feeds (the
route files are `page.blog.tsx` and `route.blog.ts`; `next.config.ts` adds those page extensions only when the switch is on), the
post is not rendered, and Blog is missing from the title bar, footer, palette, sitemap, `llms.txt`, JSON-LD, feed alternates and
every check. The blog code, `src/content/blog` and the tests stay. `BLOG_ENABLED=1` turns it all on (run `npm run render` after
changing it, and use the same value for the build and for `npm run e2e`); `make site-blog-check` runs the site that way.

## Hosting

`SITE_URL` and `BASE_PATH` are build inputs; `pages.yml` reads them from the repository variables of the same names. With neither
set it deploys to the interim address `https://seyal-org.github.io/seyal/` (the address the Astro docs used), so readers see no
change at cutover. The production domain is `https://seyal.sh`; its DNS is managed in Cloudflare, but GitHub Pages has
no custom domain configured yet. Once the launch gate passes, set `SITE_URL` to that origin, leave `BASE_PATH` empty,
and configure the Pages custom domain and Cloudflare DNS. A production host also has to pass the language launch gate
(`scripts/launch-gate.mjs`, LAUNCH.md). Rollback: revert the cutover commit and Pages redeploys the Starlight site from `main`.

## Run, build, preview

Node.js 22.23.4 or newer (`.nvmrc` is 24).

```sh
cd website
npm ci
npm run dev                       # http://127.0.0.1:8766
SITE_URL=http://127.0.0.1:8767 npm run build   # writes out/
npm run preview                   # serves out/ at http://127.0.0.1:8767
```

Configuration (build-time, validated in `src/lib/env.ts`): `SITE_URL` (absolute origin, **required**
for a production build), `BASE_PATH` (`''` or e.g. `/seyal`), `HOST_TARGET` (`generic` default).

## Shell (slice 2)

- `site/nav.ts` is the only list of pages: title bar, footer, palette and 404 read it.
- `site/releases.ts` owns the footer's `Describes build:` value (see Release data below); consumers use `BUILD`.
- Theme (`dark` default, `light`) and motion (`on`/`off`, follows `prefers-reduced-motion` until chosen)
  live in `localStorage` (`seyal.theme`, `seyal.motion`; the mockups' `seyal.v7.motion` is read as a
  fallback). A blocking inline head script (`site/prefs-script.ts`) sets `<html data-theme data-motion>`
  before first paint; `usePrefs()` reads the same attributes.
- The palette (Ctrl or Cmd+K, or `/` outside text fields) loads on first open. It searches a list of
  `PaletteSource`s (`components/chrome/palette-sources.ts`); pages and the Pagefind index (docs and blog, loaded on first open).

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

## Home sections (slice 4a)

`components/home/sections.ts` is the ordered list of Home sections below the hero (`compare`, `needs-you`, `real-app`);
`HomeSections` renders it and `app/page.tsx` checks the claims each section shows. Slice 4b adds its sections to that list
(its comment names the places). Every section is a Server Component with plain HTML copy, so no-JS visitors, crawlers and
agents read everything. No server-rendered `style` attribute anywhere; runtime values are set through CSSOM.

- **Compare.** `CompareSlider` (client, route chunk) wraps two server-rendered panes: a generic plain terminal drawn in HTML and
  the real capture. The accessible control is a native `<input type="range">` laid invisibly over the picture (0 to 1000, so a drag moves
  about a pixel at a time); arrows and Page keys are overridden to move 5 and 20 percent, Home and End stay native. The divider is
  drawn from one CSS variable (`--f`) written straight to the DOM, so dragging causes no React renders, and `touch-action: pan-y`
  keeps vertical scrolling. Before and After are a native radio group that animates it. Without JS (`@media (scripting: none)`) and with
  motion off (toggle or OS) the CSS shows both panes side by side and hides the range and the radios. Maths: `compare-math.ts`.
- **Needs you.** `StatusBoard` shows five sample rows (`site/demos.ts`, validated by `demos-schema.ts`, states from `site/states.ts`).
  What it says follows the docs: Agents & processes lists running programs; a status in words exists only for agents Seyal can tell the
  state of, observed on the terminal or claimed by the agent or a hook, and each such row says which; builds, tests and logs are shown
  as "Running" without one. The server renders the final state: for an agent the word as real text (`.sr-only`) plus `aria-hidden`
  flap cells. On a screen wider than 820 px, with motion on, the words flip once from Working to the final state when the board first
  enters the middle 70 percent of the viewport (`lib/splitflap.ts`: pure `planWord`, WAAPI for the flip). Narrower screens and motion off
  show the final state; the Play button runs it. The button uses `aria-disabled` while a play runs, so focus stays. A `role="status"` line
  announces the final state once. After the last flap lands nothing runs. The flaps use the dark-theme status colours on dark faces in both
  page themes (checked by `tests/contrast.test.ts`).
- **Claims.** `site/claims.ts` (schema, registry, chip labels) and `site/claims-check.ts` (the build-fail rules, Node only):
  shipped needs `since` equal to the release pin (the newest public release in the release data; none while there is none), planned only on Release status and
  Changelog, experimental needs `tested` and `notTested`, preview needs "Not in release <tag>" in the cited docs section, and the source
  file and anchor must exist. A chip reaches a page only through `components/ClaimChip.tsx`, which runs the rules for its claim and surface
  when it renders (a test fails if anything else uses `claimChipLabel`). `jump-to-blocked` is a Preview chip next to Cmd+J; the Features, Security and Changelog pages add their own claims (`feature-*`, `security-*`, `planned-*`). It is text, not a link, until the docs pages exist (slice 7). `site/denylist.sha256` and `site/denylist.ts` are the hashed
  denylist of names that must not appear in copy or tests; the names stay private.
- **Real app.** Two captures with sized `<picture>` (AVIF, WebP, JPEG, three widths each), lazy. `Parallax` loads a 0.6 KB chunk
  that writes `--py` on `[data-depth]` figures on scroll; the CSS makes it a transform, so layout never moves. Nothing runs while the
  page is still. Captions follow plan section 6f. Provenance and the conversion command: `ASSETS.md`; script: `scripts/make-images.mjs`
  (`--check` verifies; sharp is a pinned devDependency, macOS-verified only, so CI does not run it). `tests/images.test.ts` also checks each
  recorded commit with `git cat-file` and skips on a shallow clone.
- **Checks specific to this slice:** `tests/claims.test.ts`, `demos`, `splitflap`, `compare`, `parallax`, `images`, `sections`;
  `e2e/home-sections.spec.ts` (no-JS content, slider keyboard and drag, board plays once and replays, reduced motion, CLS, parallax,
  CSP, idle frames, axe in both themes at 390 and 1440).

## Home sections (slice 4b)

The registry now continues with `how`, `actions` and `follow` (the one-checkout-per-change section is not built yet). Each of the
first two is a scroll-driven scene with the same structure: a server-rendered figure (a dark panel with the still diagram as real
text and CSS) inside a wrapper `[data-stage]`. On a wide screen (900 px and up) with motion on and scripting, CSS reserves a tall
wrapper with a sticky stage from the first paint (`html[data-motion]` is set before it), and a small client component
(`ExplodedPanel`, `ActionsPanel`) loads the animation chunk when the section is within 600 px of the screen. Below 900 px nothing
is pinned: the scene plays as its panel crosses the screen. The client sets `data-view` on the panel (`static`, `scene` or
`canvas`) once the animated layer has drawn, and `data-pin="off"` on the wrapper if it cannot run (no WebGL2, chunk or image error,
lost context), which also drops the reserved height. Motion off (toggle or OS) shows the still diagram and no reserved height; the
toggle switches it back on without a reload. `lib/keep-position.ts` (in the route chunk, not the shared bundle) records an anchor (the sticky stage at the reading line, else the block there) while scrolling and a layout effect puts it back after a motion change, so the page does not jump when the reserved scroll length comes or goes (right at the end of the page the browser clamps the scroll position and nothing can undo that).

- **How (exploded view).** `scenes/exploded/`. CSS 3D transforms only; `exploded-math.ts` is the tested maths, `engine.ts` (about
  2 KB gzip, lazy) cuts five planes from the real capture (`activity-sidebar`, 1280 px WebP, passed in as a prop) and adds two slabs
  (service, programs). Transforms are set through CSSOM from the scroll position; frames run only while scrolling or easing.
  The copy is limited to `terminal/session-state.md` and `start/concepts.md`: what closing the window, closing a pane, quitting and
  restarting each do. Live handoff (ADR-0004) is not claimed, it has no customer docs. The figure says it is a diagram.
- **Actions.** `scenes/actions/`. The earlier cell-field animation, ported from the approved prototype: `cells.ts` (cell buffer,
  the routes scene, the diagonal reflow), `gl.ts` (atlas, one-triangle WebGL2 shader with bloom and the cell-snapped pointer
  light), `engine.ts` (lazy, about 6 KB gzip). The section is a full-bleed dark stage in both themes (local tokens), the canvas fills it behind the words (the scene on the right 55 percent, the '+' grid everywhere) and the pointer light follows the mouse anywhere over the section; page text sits over the quiet left side in light colours on #0f1013. The canvas is created fresh for every start (a context released with loseContext() cannot be reused); a lost context shows the diagram without changing the section's height, a restored one starts a new canvas, and a change of device pixel ratio rebuilds the grid. Frames: only while the scroll eases to its target, when the pointer enters another cell and on resize; none off screen,
  with the tab hidden or at rest (the prototype's cursor blink was dropped). DPR capped at 2 (1.5 coarse). A lost context disposes
  everything and returns to the diagram. The facts shown (`site/actions-sample.ts`) are checked against the docs by
  `tests/actions.test.ts`; the output list is labelled a shortened sample.
- **Follow.** The closing section reads the release state: a public beta links to Download and the docs; without a public release it links to GitHub Releases and the docs.
  No install command. `site/pending-routes.ts` is the one typed list of routes a later slice builds (empty now); `tests/links.test.tsx` fails an internal link
  that is neither built nor listed, and `check-site-links` on `out/` checks the real thing.
- **Checks specific to this slice:** `tests/actions.test.ts`, `exploded.test.ts`, `links.test.tsx`, additions to `sections.test.tsx`;
  `e2e/home-4b.spec.ts` (no-JS content, anchors, pinned progress, pointer light, idle frames, context loss, no WebGL2, motion off,
  phone, CSP, CLS, axe in both themes at 390 and 1440 with both scenes live).
## Features page (slice 5)

`/features/` is a Server Component page over `site/features.ts`, the only list of features: id, title, copy, `docsPath`
(plus `moreDocs`), `claim`, preview kind and `proof` phrases. A feature's status chip is `components/ClaimChip.tsx` for the entry
`feature-<id>` of `site/claims.ts`, the one status vocabulary (shipped, preview, experimental, planned), so the claims rules run on
every feature: shipped needs a release, planned never reaches this page, a preview's docs must say "Not in release <tag>", an
experimental claim states what was and was not tested. Features whose docs carry no status marker (jobs, headless, platforms) have
no claim and show no chip. `tests/features.test.ts` reads `website/src/content/docs` and also fails when a cited file is missing,
a proof phrase is no longer in its docs file, or a proof rests on a row whose section contradicts the chip.

Decisions:
- `/docs/...` links are real routes since slice 7 (`/` links are checked by `check-site-links` on `out/`).
- Visual baselines were added in the hardening slice (see Visual regression); this slice's review screenshots are not baselines.
- The `configuration-themes-plugins` anchor holds configuration and themes; plugins (Experimental) have their own `plugins` section.

Previews are labelled samples; every command and output line is traced to the docs files listed in `DemoDef.docs` (verbatim phrases, checked by a test). `site/feature-demos.ts` holds typed transcripts (commands from the docs; a test checks every
action name against the docs corpus). `lib/demo-engine.ts` is a pure state machine; the server renders the final state, so
with no JavaScript every transcript is readable text. `DemoPlayer` (client) plays a preview once the first time a third of it is on screen (wide screens, Motion on), then offers Replay.
Below 820 px, or with Motion off, it stays on the final state and the button says Play; switching Motion off during a replay stops it at the final state. While replaying, a hidden copy of the final transcript keeps the height
steady. Marks like `[[g:text]]` become classed spans; nothing is set as HTML. Screenshots are the shared `<picture>` set in `public/images/app/` (one pipeline, `scripts/make-images.mjs`; see ASSETS.md).
`FEATURE_SHOTS=<dir> npx playwright test e2e/features.spec.ts -g screenshots` writes review screenshots (not baselines).
## Release data, Download, Changelog, Security, FAQ, About (slice 6)

- `scripts/make-releases.mjs` (run by `npm run releases` and by the `pre` hook of dev, build, typecheck, lint and test) writes
  `site/generated/releases.json` (git-ignored) from `git tag` and the commit each tag points to. It is deterministic (no clock),
  validated by `site/releases-schema.ts` (zod), and without Git or tags it writes an empty list, which the site reads as
  "no public release". **Git cannot say whether a tag is public**, so `site/release-states.ts` is the one hand-kept table
  (tag to `tag-only | draft | withdrawn | beta | stable`). Table and Git must agree: the build fails for a `v*` tag missing from
  the table and for a listed tag missing from Git (a shallow clone; CI checks out with `fetch-depth: 0`; set
  `RELEASES_ALLOW_SHALLOW=1` for a local scratch build only). A public state needs `evidence` (the tag's release page and the date
  checked) and only public entries may carry notes; the schema and tests enforce both.
- `deriveDownloadState` gives `no-public-release | prerelease-available | stable`. `site/download.ts` `installOptions` is the only
  source of install commands and archive links and returns nothing without a public release; the Download page, a build-from-source
  pointer (README commands) and links to follow progress are what remains. Tests render all three states and grep the HTML.
- The footer pin comes from the same data: a public release names its tag, otherwise `main @ <commit>` (development build).
- `site/faq.ts`, `site/security-points.ts`, `site/milestones.ts` and `site/about.ts` are typed content; every entry lists
  repository paths (`tests/sources.test.ts` checks they exist). FAQPage JSON-LD is a later slice and will reuse `FAQ`.
  Pages use a local `StateChip`; claim chips come from the claims registry in another slice.
- Source links point at the default branch on GitHub until the docs routes exist (slice 7).

## Plan deviations and decisions

One list of everything that differs from `PRODUCTION-PLAN.md` or was decided during the work, newest items last. Each can be vetoed by the owner.

- Release data (2026-12-22, slice 6): PRODUCTION-PLAN section 2 has `scripts/site-releases.mjs` write a committed `website/data/releases.json` from
  `git tag` plus `gh release view`. Here the build derives the list from Git alone and a small committed table
  (`site/release-states.ts`) records the one thing Git cannot know, whether a tag is public. Reason: CI has no `gh` credential (the
  supply-chain gate allows only `GITHUB_TOKEN`) and a generated, git-ignored file cannot drift from the tags. The cost is a manual
  edit when a release goes public, guarded by required evidence, the tag-agreement check and the Download tests. The plan's offline
  check that every `v*` tag has an entry is the build failure described above. Revisit if releases become frequent.
- Robots (slice 8, owner decision 2026-12-22): `/_next/` is not disallowed in `robots.txt` (the plan disallows it), because crawlers need the CSS and JavaScript to render pages; only `/404` is disallowed.
- Title separator (slice 8): ` | ` (`FAQ | Seyal`), not the plan's ` · `, matching the shell slices; one constant in `site/seo.ts`.
- Sitemap (slice 8): one `sitemap.xml`, not an index with three children.
- No `/changelog.xml` (an Atom feed of public releases) yet; the beta release pages and Changelog page carry the current release information.
- No OSV-Scanner in `ci-security.yml`: no OSV action or binary is used elsewhere in the repository. The gates are the licence check, `npm audit` (high and critical block, moderate weekly) and the lockfile integrity check.
- No `SearchAction` JSON-LD: the site search is a palette, not a URL template.
- The required `docs` job checks out the full history (`fetch-depth: 0`, for git-derived dates) and has a 25 minute timeout because it runs the whole static gate; the heavy checks belong in `site-e2e` and `site-quality`.
- Motion library (2026-12-23): `motion` and `MotionConfig` were removed (nothing used them; -219 B gz); preferences are plain `data-theme` and `data-motion` attributes.
- Visual baselines (2026-12-23): linux/amd64 pinned container, see Visual regression.
- Blog (owner decision): off for launch behind `BLOG_ENABLED` (Feature switches).
- Home (2026-12-23): the v7 section "One checkout per change" is **not** built. The docs support worktrees and review (`terminal/test-in-a-worktree`, `terminal/git-review`) and the Features page covers them with their status chips, but a Home section needs its own claim, demo and wording review against those docs, and an unreviewed claim on the front page is worse than the omission. Add it as a typed claim plus demo in a separate change.
- Hosting (cutover): the Next export deploys to the interim Pages address (`/seyal`) with no configuration, so the existing docs URLs keep working through the redirect stubs; `SITE_URL` and `BASE_PATH` repository variables move it to a custom domain. See Hosting.
- Launch gate: a production-host build fails while any `site/langs.ts` entry is `reviewed:false` (`scripts/launch-gate.mjs`); `*.github.io`, preview hosts and localhost are exempt, `ALLOW_UNREVIEWED_LANGS=1` overrides.
- Update-check wording (2026-12-23): the site, the FAQ and the docs now say the update check is the one network call Seyal makes by itself (on request, or daily if `update.auto_check` is on, which is off by default); this follows `crates/seyal-term/src/update.rs`.
- Not built: `docs/index.json`, sitemap index with child files, `humans.txt` (the plan skips it), `/agents.md` (not in the plan), per-post OG images.

## SEO and agent surface (slice 8)

Everything below is generated from the typed registries at build time (no runtime JavaScript added; shared JS is unchanged).

- **Metadata**: `site/seo.ts` is the one helper. `pageMetadata` writes the title (`<Page> | Seyal`, or the page title alone when the suffix would pass 60 characters),
  description (50 to 160), canonical (`SITE_URL` + `BASE_PATH` + route, trailing slash), `robots: index, follow`, Open Graph, Twitter `summary_large_image`, the Atom feed
  link and, where a twin exists, `<link rel=alternate type=text/markdown>`. Marketing pages come from `MARKETING_SEO`; docs and blog pages pass their frontmatter. Layout no longer sets `noindex`;
  only `/404` and redirect stubs are noindex.
- **Social images**: `public/og/{default,docs,blog}.png` (1200 by 630), one per page type, made by `node scripts/make-og.mjs` (sharp) from the wordmark cells and a 5 by 7 cell bitmap for the DOCS and BLOG labels, so no font is involved. `site/og-sources.json` records the SVG hash; `tests/og.test.ts` and `npm run og:check` verify it. Provenance: `ASSETS.md`.
- **Generated at postbuild** (`site/discovery-emit.ts`): `robots.txt` (from `site/crawlers.ts`: search, retrieval and training crawlers all allowed, only `/404` disallowed, sitemap listed; `/_next/` is allowed, see Plan deviations and decisions), `sitemap.xml`
  (one file, about 50 URLs; docs `lastmod` is the git commit date, posts use their own date, other pages have none), `llms.txt` (llmstxt.org shape, status line from release data), `llms-full.txt`
  (every docs twin in llms.txt order, each after a `Source:` URL; cap 1,000,000 bytes, build fails above it), `.well-known/security.txt` (RFC 9116; Contact is parsed from `SECURITY.md`; Expires is the build date + 300 days, `SOURCE_DATE_EPOCH` fixes it; Canonical is the host-root URL),
  `.nojekyll`, and `/raw/{home,features,download,security,faq,about,privacy}.md` from the same data as the pages. The docs twins (`/raw/<path>.md`) are unchanged.
  `robots.txt`, `llms.txt` and `security.txt` count only when served from the host root; under a `BASE_PATH` they are emitted but not effective.
- **JSON-LD** (`site/jsonld.ts`, one `<script type="application/ld+json">` per page, one `@graph`): Organization and WebSite everywhere; SoftwareApplication on Home and Download (no offers, price, rating or download URL; `softwareVersion` only with a public release);
  FAQPage on the FAQ (answers equal the visible text, checked); TechArticle and BreadcrumbList on docs; BlogPosting and BreadcrumbList on posts. No SearchAction: the site search is a palette, not a URL. `site/jsonld-validate.ts` has required and allowed properties per type and rejects anything else.
  A JSON-LD block is data, not script: it is not hashed in the CSP and no violation occurs (e2e checks).
- **Header-capable hosts** (`site/policy.ts`, `site/emit.ts`): every response gets `Link: </llms.txt>; rel=describedby`, and each docs Markdown twin gets `Link: <page URL>; rel=canonical` on Cloudflare, Netlify and Vercel (nginx gets the first only: per-file headers need a `map`). GitHub Pages cannot send headers; the HTML pages carry the canonical and the twin link, and robots.txt keeps the twins crawlable.
- **Content negotiation**: static hosting cannot answer `Accept: text/markdown`. The convention is the `/raw/` twin: `/raw/<docs path>.md` for docs, `/raw/<page>.md` for the seven pages above, listed in `llms.txt`. Twins stay crawlable and indexable on purpose (agents and retrieval crawlers read them); duplicate-content risk is handled by the canonical `Link` header where a host supports it.
- **Checks**: `npm run check-seo` (after a build; `scripts/seo-checks.mjs`) covers unique title, description and canonical, Open Graph, one h1, heading order, image alt, JSON-LD validity, sitemap equals the set of indexable pages, robots groups, llms.txt shape and links, security.txt, manifest and icons, no e-mail or local path in generated files. `tests/seo-out.test.ts` runs it in vitest over `out/` only with `CHECK_BUILD_OUTPUT=1` (otherwise `npm test` depends on whatever build happens to be in `out/`, which can be stale or built for another origin or base path) and breaks one thing at a time to prove each rule fails. `scripts/truth-lint.mjs` now also covers metadata, JSON-LD values, `llms*.txt` and every Markdown twin.
- **Rich results**: FAQPage and SoftwareApplication are emitted for machines, not for a rich result. Search engines limit FAQ rich results to a few authoritative sites, and SoftwareApplication is eligible only with a rating or an offer, both deliberately absent. Run the Rich Results Test and a schema validator by hand before launch (not done in this slice).
- **security.txt**: Canonical is always `SITE_URL` + `/.well-known/security.txt` (the only place RFC 9116 accepts it), also when `BASE_PATH` is set, where the file is emitted under the base path but is not effective. `Expires` is build date + 300 days. `scripts/check-security-txt-fresh.mjs <URL|file> [--days 30]` fails when a file expires sooner (unit tested); `ci-extended.yml` runs it weekly against the repository variable `SECURITY_TXT_URL` and skips while it is unset. Setting that variable to the deployed URL is part of slice 12.
- **RSC payloads**: the static export also writes `index.txt`, `__next.*.txt` files beside each page (React Server Component data for client navigation). They are not pages, are not in the sitemap or llms.txt, and nothing links to them as documents; they are not blocked in robots.txt (the client fetches them) and are text, so they pass the truth lint like any other text file.
- **Content types**: `site/policy.ts` `TYPED_FILES` and `RAW_PREFIX` give the discovery files `text/plain; charset=utf-8` (sitemap `application/xml`) and the twins `text/markdown; charset=utf-8` in `_headers` (Cloudflare, Netlify), `vercel.json` and nginx (`charset utf-8`, `charset_types`, a location per twin with its canonical `Link`). GitHub Pages serves `.md` as it chooses.
- **Checks in CI**: `npm test` always runs the SEO rules on a synthetic tree (`tests/seo-fixture.ts`) at the root and under `/seyal`, breaking one thing at a time; `check-seo` reads the origin and base path from the build, and the docs job also builds with `BASE_PATH=/seyal` and checks that.

## Security policy and host files

Redirect precedence by host: Vercel runs `redirects` before the file system and nginx matches the exact `location =` before `try_files`, so the stub files never shadow them; Netlify needs `301!` (emitted).

`site/policy.ts` holds the CSP, security headers, cache rules and redirects. After `next build`,
`scripts/postbuild.mjs` (npm `postbuild`) rewrites every page with a `<meta http-equiv="Content-Security-Policy">`
whose `script-src` lists `'self'` plus the SHA-256 of each inline script Next emitted (no `unsafe-inline`; styles
are `'self'` only), writes meta-refresh stubs for `REDIRECTS`, and writes the files for `HOST_TARGET`:

| `HOST_TARGET` | Output |
|---|---|
| `generic`, `github-pages` (default) | meta CSP and redirect stubs only |
| `cloudflare`, `netlify` | `out/_headers`, `out/_redirects` (Netlify: every rule is `301!`, forced, because each legacy URL also exists as a stub file and an unforced rule loses to a file; Cloudflare Pages keeps the plain `301`, its precedence over an existing file is unverified, and the stub's meta refresh and script are the fallback there) |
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
- **Link check.** `node scripts/check-site-links.mjs --dir out --base ""` (no `--pending`: every internal link in `out/` must resolve).
- **Feeds.** Atom at `/blog/feed.xml`, aliased at `/feed.xml`. Entry ids and links are built from `SITE_URL` + `BASE_PATH`, so changing the host or domain changes them.
- **Redirect stubs** keep a `#fragment` through one inline script allowed by its hash in the stub's own policy; with JavaScript off the meta refresh still lands on the page, without the fragment.
- **Outside a git checkout** (a source tarball) set `SEYAL_REPO_ROOT` to the repository root; without git history only "last updated" dates are left out.
- **Sidebar on phones** is a CSS-only disclosure (closed from the first byte, so no layout shift; the e2e test caps CLS at 0.02).
- `next dev` does not serve `/images/`, `/raw/` or `/pagefind/`; use `npm run build && npm run preview`.

## End-to-end tests (Playwright)

```sh
SITE_URL=http://127.0.0.1:8768 npm run build   # the tests serve out/ on a random free-range port per run (E2E_PORT pins it)
npx playwright install chromium                # or: PW_CHANNEL=chrome to use an installed Chrome
npm run e2e
```

They cover theme and motion toggles, a no-flash check with all framework scripts blocked, palette keyboard use,
zero `securitypolicyviolation` events and an injected-script block, the skip link, the 404 page, target sizes at
390 px, and `@axe-core/playwright` (WCAG 2.x A/AA and 2.2 AA tags) on home and 404 in both themes at 390 and 1440 px.
This is axe plus keyboard checks only; no screen-reader qualification. CI runs them in the non-required `site-e2e` job (`.github/workflows/ci.yml`) and `make docs-check` runs them too. Tests wait for `<html data-ready>`, which the palette provider sets once React has attached its handlers.

## Checks

```sh
npm run typecheck && npm run lint && npm test
npm run licenses:self-test && npm run licenses   # lockfile licences vs deny.toml [licenses] allow
npm run audit:prod                               # npm audit --omit=dev, high and critical (blocks CI)
npm run audit:moderate                           # moderate advisories (weekly job in ci-extended.yml, not a PR gate)
npm run size                                     # shared and per-route JS vs size-baseline.json
make docs-check                                  # from the repo root: the static gate, as CI runs it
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
- **Wired today**: `pageview`, `docs_search_open`, `outbound_github_click`, `web_vitals`. 
  **Planned** (registry `status: 'planned'`, not listed on the privacy page until wired): `download_click`, `copy_install_command`
  (only where a release allows install commands), `section_reached`, `demo_replay`, `language_hover` (nothing on the page fires it yet). The slice that adds each page adds its attributes and flips the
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
- **e2e** needs two extra builds: `npm run e2e:variants` (writes `out-console/`, `out-plausible/`), then the default build; `make docs-check` does it.

## Hardening: quality gates (slice 10)

Fast checks run in `make docs-check` and the `site-e2e` job; the heavy ones are separate (`make site-quality`, CI job
`site-quality`, **not a required check**, like `site-e2e`).

| Check | Command | Where |
|---|---|---|
| Keyboard walk per page type (skip link first, no trap, every stop visible, unobscured, ringed), reduced motion, forced colors, 320 px with text at 200 %, WCAG 2.5.8 target size (24 px) | `npm run e2e` (`e2e/a11y-deep.spec.ts`) | fast |
| Layout shift on home, features, docs, download at 390 and 1440 px (CLS <= 0.02) and an interaction-latency proxy | `npm run e2e` (`e2e/perf.spec.ts`) | fast |
| Lighthouse gates, mobile and desktop, median of 3 | `npm run lhci` | heavy |
| WebKit and Firefox smoke | `npm run e2e:browsers` | heavy |
| Visual regression (Chromium, pinned container) | `npm run e2e:visual:docker` | heavy |

**Lighthouse.** `scripts/lighthouse.mjs` drives Lighthouse 13.9.1 (the node API, exact-pinned dev dependency) against `out/` on a local
preview server, with Chromium from the Playwright download. Gates are in `lighthouse-budgets.json`: performance >= 0.9,
accessibility = 1, best practices >= 0.95, SEO = 1 on home, features, a docs page, a blog post, download and privacy, plus the plan's mobile
lab budgets (LCP <= 2.0 s, CLS <= 0.02, TBT <= 150 ms). `@lhci/cli` was not used: it pulls 217 packages (express, inquirer, ...) and needs
a second licence exception (`argparse`, PSF-2.0) on top of `graceful-fs` (BlueOak-1.0.0, dev only, added to the dated exception list); Lighthouse alone
needs one. Lab numbers use Lighthouse's simulated throttling (slow 4G, 4x CPU) on a machine with no GPU (software WebGL), so they are lower
bounds for GPU devices and are not field data. Measured on 2026-12-23 (median of 3, load average 25 to 95 on the build machine):

| Preset | Page | Perf / A11y / BP / SEO | LCP ms | CLS | TBT ms |
|---|---|---|---|---|---|
| mobile | / | 98 / 100 / 100 / 100 | 1657 | 0 | 149 |
| mobile | /features/ | 98 / 100 / 100 / 100 | 1804 | 0 | 12 |
| mobile | /docs/start/quick-start/ | 100 / 100 / 100 / 100 | 1353 | 0 | 13 |
| mobile | /blog/why-the-window-is-only-a-client/ | 100 / 100 / 100 / 100 | 1204 | 0 | 10 |
| mobile | /download/ | 100 / 100 / 100 / 100 | 1353 | 0 | 9 |
| mobile | /privacy/ | 100 / 100 / 100 / 100 | 1054 | 0 | 12 |
| desktop | all six | 100 / 100 / 100 / 100 | 283 to 445 | <= 0.0011 | 0 |

The home mobile TBT is the one tight number (149 of 150 ms): without the hero chunk it is 0, so the cost is the WebGL start-up (context, shader link,
atlas, mask). The renderer now starts in three tasks (`CellFieldRenderer.start` yields between GL setup, the glyph atlas and the mask); before that
split the same page measured 390 to 690 ms. On this machine single runs ranged from 137 to 1,270 ms under load, so a red TBT on a loaded runner means
"re-run on a quiet machine", not "regression"; read the report before acting.

**Cross-browser.** Supported: the last two stable versions of Chrome, Edge, Firefox and Safari (Next 16 floor: Chrome and Edge 111, Firefox 111, Safari 16.4).
Everything beyond HTML, CSS and the skip link is enhancement: WebGL2 (hero), `Intl.Segmenter` (Firefox before 125 has none; the hero falls back to
code-point splitting inside the renderer), `requestIdleCallback` (absent in Safari; a timer is used) and `scheduler.yield` (a timer is used) all have fallbacks.
`e2e/browsers/smoke.spec.ts` runs home, slider, board, docs and palette, theme and motion toggles, no-JS content and overflow in WebKit and Firefox.
Playwright's WebKit is not Safari; manual Safari checks on macOS stay on the launch checklist. 
Results of this slice (2026-12-23): WebKit smoke 7 of 7 passed. Firefox: **not run**, Playwright's Firefox could not launch on the test Mac ("Could not find profile folder"); run `npm run e2e:browsers` on a machine where it starts.

**Visual regression.** `e2e/visual/visual.spec.ts` takes full-page screenshots of home, features, a docs page, a blog post, download and privacy at 390 and
1440 px in dark and light (motion off), plus hero and board under forced colors. The hero's WebGL layer and the commit-dependent footer line are masked; nothing else is.
Baselines (`e2e/visual/__screenshots__`) are only valid in the pinned container
`mcr.microsoft.com/playwright:v1.66.1-noble@sha256:6e51ecafc37cbc4a35e851b5610767561f89e7f0de7d2e91032b74a24f854199` (tag = the `@playwright/test` version, digest pins
the bytes): `npm run e2e:visual:docker` compares, `npm run e2e:visual:docker -- --update-snapshots` refreshes. The spec refuses to run outside Linux. Never refresh a
baseline to make a failure pass: read every changed image in the report and commit only intended changes. Raise the Playwright version and the image together.
**Visual baselines (generated 2026-12-23).** Platform: the container runs `--platform linux/amd64`, the same architecture as the `ubuntu-latest` runners that run the `site-quality` job, so one set of baselines serves the Mac and CI (on Apple silicon it is emulated and slow: about 8 minutes for the 26 shots with `--workers=2`; the screenshot timeout is 60 s for that reason). A native arm64 image was not used: Chromium's rasterisation can differ between architectures and the baselines would then fail in CI. The hero's WebGL layer, the footer's build line and (nothing else) are masked; motion is stored as off. Without the blog the set is 22 images (12 MB); the blog post's two shots exist only with `BLOG_ENABLED=1` and have no baseline yet. Stability was shown by comparing twice against the committed images (0 differences both times). Every baseline was generated from the page as shipped; a sample was opened and checked to show the right page (magenta boxes are the masked regions).

**Accessibility beyond axe.** `a11y-deep.spec.ts` found and this slice fixed: stand-alone "Source:" links on /features/ were 22 px high (now 24 px, 44 px on
coarse pointers); at 320 px with text at 200 % every page scrolled horizontally (title-bar links did not wrap; single-column grids without `minmax(0, 1fr)`
let long words, tables and code widen the page on home, features, docs pager, privacy, download; the phone-width demo header cut its status chip). Fixes: wrap
and `minmax(0, 1fr)` in the affected CSS and `overflow-wrap: anywhere` for text inside `main` (not `pre`). **Not done (owner or launch checklist):** screen-reader
passes (VoiceOver, NVDA, TalkBack), real-device zoom and Safari checks, real-GPU hero checks. Forced-colors and `prefers-contrast: more` screenshots of hero and board are
attached to the `a11y-deep` run as evidence (not baselines).

**Performance notes.** Caching is host-side: `/_next/static/**` is content-hashed and every host emitter sets `Cache-Control: public, max-age=31536000, immutable` for it (slice 2 policy);
HTML must revalidate. GitHub Pages cannot set headers and serves a fixed 10 minute cache, which is why headers are only a recommendation there.

## JS size budget

`size-baseline.json` holds the limits: 146,000 B gzip of shared framework JS (raised from 140,000 in slice 2 and from 143,000 on 2026-12-23; measured 142,524 for the default build and 142,756 for the analytics-on build, which CI and `make docs-check` now also measure with `OUT_DIR=out-plausible npm run size`). **Decision 2026-12-23:** the analytics-on build had 244 B of headroom under 143,000 after the only real saving found (dropping the unused `motion` package and its `MotionConfig`, -219 B), so the allowance moved to 146,000; per-route and lazy-chunk caps stay at 35,000. The root layout now carries `next/link` (client navigation, about 2.8 KB), the title bar, preferences and the palette trigger. Raising it again needs a PR that says why (what every route loads)
and 35,000 B gzip of route-specific JS (including inline scripts) for every route in `out/`. Measured
values for turbopack and webpack are recorded beside them. Raising either limit needs a PR that
edits the numbers and states why. Chunks loaded later (dynamic imports) do not appear in the HTML. `npm run size` finds them as the files in
`out/_next/static/chunks/` that no page references (legacy `noModule` polyfills excluded) and caps each one at
`limits.lazyChunkCapGz` (35,000 B gzip) and compared with the recorded sizes (largest to largest, +10 percent; re-record with `npm run size:record` in the PR that grows one). Today: the hero renderer 7.4 KB, the names data 1.7 KB, the palette 1.5 KB, the action scene 6.4 KB, the exploded view 2.0 KB, one 3.5 KB chunk and the 0.6 KB parallax engine. Home's route JS is 19.0 KB of 35 KB.

## Pinned on purpose

`eslint` 9.39.5 is a deliberate pin (npm marks it deprecated) until `eslint-config-next`,
`eslint-plugin-react` and `eslint-plugin-import` support ESLint 10. Review by 2027-03-01.
