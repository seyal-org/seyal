# Website asset provenance

Every image, icon and generated asset in `website/public/` and how to reproduce it. All are original
work of this repository (Apache-2.0, see `LICENSE`). No third-party design assets, icons or fonts. Outputs are
deterministic: running the generator again produces identical bytes.

| File | Generator (run from the repo root) | Notes |
|---|---|---|
| `public/icon.svg` | `python3 -I scripts/make-icon.py --web-set website/public` | Rounded dark square, the "prompt S": green prompt and cursor with a white top line. Same geometry as the macOS app icon (`Seyal.icns`). |
| `public/favicon-32.png` | same command | 32 px, transparent corners. Covers legacy browsers; there is no `favicon.ico`. |
| `public/favicon.png` | same command | 48 px, transparent corners. |
| `public/apple-touch-icon.png` | same command | 180 px, full bleed and opaque (iOS applies its own mask). |
| `public/icon-192.png`, `public/icon-512.png` | same command | Web app manifest icons. |
| `public/icon-maskable-512.png` | same command | Full bleed; the glyph is drawn at 88 percent to stay inside the 80 percent safe circle. |
| `public/wordmark.svg` | `node website/scripts/make-wordmark.mjs` (or `cd website && node scripts/make-wordmark.mjs`) | "Seyal" as cells on a 5 by 8 bitmap grid defined in the script. No font involved. |
| `public/og-base.svg` | same command | 1200 by 630 base for the Open Graph image (slice 8 adds the per-page text). |
| `public/og/default.png`, `docs.png`, `blog.png` | `node website/scripts/make-og.mjs` (`--check` verifies) | 1200 by 630 Open Graph images: the app icon and wordmark cells on the panel colour with an accent bar; the docs and blog images add DOCS or BLOG in cells from a 5 by 7 bitmap in `site/og-svg.ts`. No font. `site/og-sources.json` holds the SVG hashes. Rendered with sharp (macOS), PNG bytes are not checked on other platforms. |
| `public/images/blog/logo-change.png` | Rendered in Chromium from two SVGs | The logo before (`website/public/icon.svg` before commit `358efdaf`) and now, side by side for the blog post. |
| `public/images/blog/agents-together.png` | `docs/screens/blog/agents.sh OUT.png`, then the title bar (108 px) cut off | Four stand-in agents with synthetic text, rendered on Linux. |
| `src/app/manifest.ts` | n/a | Emits `manifest.webmanifest`; colours are the dark tokens from `site/prefs-script.ts`. |

The hero word is not an asset: it is drawn at runtime from `site/langs.ts` with the visitor's system fonts, so
nothing is bundled. The 64 names are transliterations of the product name and still need native-speaker review
(`reviewed: false`) before launch.


## App screenshots (Home and Features)

Captures (the three on Home and the eight on /features/), resized and otherwise unchanged, from `docs/screens/` (synthetic content from the offscreen scene runner, `docs/screens/capture.sh`; the
source files are the repository's own, Apache-2.0). They are resized, not edited, to three widths (640, 1280, 1920 px) and
three formats (AVIF, WebP, JPEG fallback) by one deterministic script. The page captions them
"Synthetic sample from a development build, rendered offscreen by the scene runner. Added to the repository in <sha>", where the sha
is the commit that last changed the source file (`git log -1 -- <file>`), not the build that rendered it.

Convert (dev time only; CI does not run it; the outputs and `site/images.json` are committed):

```sh
cd website
node scripts/make-images.mjs            # rewrite
node scripts/make-images.mjs --check    # verify the committed files are byte-identical to a fresh conversion
```

The script uses `sharp`, an exact-pinned devDependency (0.35.6, Apache-2.0; its libvips binaries are LGPL and covered by
the dated exceptions in `scripts/npm-license-exceptions.toml`). Only the script loads it; the site build and the browser never do.
`--check` was verified byte-identical on macOS (arm64) only; encoder output can differ on another platform or sharp version,
so CI does not run it. Regenerate on macOS and review the diff when the pin changes. Fixed encoder settings: AVIF q70 effort 6 4:4:4, WebP q88 effort 6, JPEG q84 mozjpeg
4:4:4, Lanczos3 resize, no metadata.

| Source | sha256 of the source | Outputs | Source commit |
|---|---|---|---|
| `docs/screens/26-activity-sidebar.png` | `ab3cbdb389b04aa18b810901fbf31b922466675bfe97c511d6b94b3433b1c946` | `public/images/app/activity-sidebar-{640,1280,1920}.{avif,webp,jpg}` | 5495162dd |
| `docs/screens/09-tabs-agent.png` | `8ba91071cb93c3504dfc8e8ffdd51e138cd3c23e1b46181c0552d5806cefa2eb` | `public/images/app/tabs-agent-{640,1280,1920}.{avif,webp,jpg}` | 5495162dd |
| `docs/screens/11-light-theme.png` | `8776c462d4f8c1bed24a2ee7a6a496b4e30850dc4a2e7d08bcb465399853fa2c` | `public/images/app/light-theme-{640,1280,1920}.{avif,webp,jpg}` | 5495162dd |
| `docs/screens/07-approval-toast.png` | `c4855cf6b1912778d29bb0e854a0ed292dc2037ccb2e912af133555c085d3736` | `public/images/app/approval-toast-{640,1280,1920}.{avif,webp,jpg}` | 5495162dd |
| `docs/screens/25-session-switcher.png` | `6fe51af99ee7ba9876e50fcc1a0e837ab99b8630d6b9832f665ff2d38d6f5993` | `public/images/app/session-switcher-{640,1280,1920}.{avif,webp,jpg}` | 5495162dd |
| `docs/screens/03-split-right.png` | `856da632992f0fc06469f692b5cd518848b5be22b243bc419b1971921f954bf9` | `public/images/app/split-right-{640,1280,1920}.{avif,webp,jpg}` | 5495162dd |
| `docs/screens/05-palette-pane.png` | `4ebb421252203fcce5a9703995ad7063bf5122c1c281de5db4ce6c3b885899b4` | `public/images/app/palette-pane-{640,1280,1920}.{avif,webp,jpg}` | 5495162dd |
| `docs/screens/21-zoomed.png` | `1d58922b253216e78cbc9f630406552690ab34d2f6db80c6a462e14a568445f2` | `public/images/app/zoomed-{640,1280,1920}.{avif,webp,jpg}` | 5495162dd |
| `docs/screens/40-handover-idle.png` | `67aabb3d320c0859c23e7ff212fdbc2be25f836c9a913ab6e0934d348e77e351` | `public/images/app/handover-idle-{640,1280,1920}.{avif,webp,jpg}` | b17bdb78d |
| `docs/screens/41-handover-working.png` | `6b6b6fbcf4aa1bfbad32855f5b459fbcee5a640b2b6687dc9f265cc8c659fac5` | `public/images/app/handover-working-{640,1280,1920}.{avif,webp,jpg}` | b17bdb78d |
| `docs/screens/42-handover-done.png` | `99592e3be99956335aa9700ce0a78cb2dfdf4b0c5f4adee73c4054b63180ed0a` | `public/images/app/handover-done-{640,1280,1920}.{avif,webp,jpg}` | b17bdb78d |
| `docs/screens/43-approval-ask.png` | `b08fdb7d70ef215ba15e3f1bbe91f618e8568f54bfd74690ea2a5c13a842be93` | `public/images/app/approval-ask-{640,1280,1920}.{avif,webp,jpg}` | b17bdb78d |
| `docs/screens/44-approval-allowed.png` | `55fcc22535c23e82ae312ab240f2831f4f8e45c47019311f6e48a2173413f304` | `public/images/app/approval-allowed-{640,1280,1920}.{avif,webp,jpg}` | b17bdb78d |

The tests (`tests/images.test.ts`) check every source hash, every output hash and this table.
