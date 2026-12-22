# Website asset provenance

Every image, icon and generated asset in `website/next/public/` and how to reproduce it. All are original
work of this repository (Apache-2.0, see `LICENSE`). No third-party design assets, icons or fonts. Outputs are
deterministic: running the generator again produces identical bytes.

| File | Generator (run from the repo root) | Notes |
|---|---|---|
| `public/icon.svg` | `python3 -I scripts/make-icon.py --web-set website/next/public` | Rounded dark square, prompt chevron, cursor. Same geometry as the macOS app icon (`Seyal.icns`). |
| `public/favicon-32.png` | same command | 32 px, transparent corners. Covers legacy browsers; there is no `favicon.ico`. |
| `public/apple-touch-icon.png` | same command | 180 px, full bleed and opaque (iOS applies its own mask). |
| `public/icon-192.png`, `public/icon-512.png` | same command | Web app manifest icons. |
| `public/icon-maskable-512.png` | same command | Full bleed; the glyph sits well inside the 80 percent safe zone. |
| `public/wordmark.svg` | `node website/next/scripts/make-wordmark.mjs` (or `cd website/next && node scripts/make-wordmark.mjs`) | "Seyal" as cells on a 5 by 8 bitmap grid defined in the script. No font involved. |
| `public/og-base.svg` | same command | 1200 by 630 base for the Open Graph image (slice 8 adds the per-page text). |
| `src/app/manifest.ts` | n/a | Emits `manifest.webmanifest`; colours are the dark tokens from `site/prefs-script.ts`. |

The hero word is not an asset: it is drawn at runtime from `site/langs.ts` with the visitor's system fonts, so
nothing is bundled. The 64 names are transliterations of the product name and still need native-speaker review
(`reviewed: false`) before launch.

Not yet generated: the per-page Open Graph images (slice 8).

## Home screenshots (slice 4)

Captures, resized and otherwise unchanged, from `docs/screens/` (synthetic content from the offscreen scene runner, `docs/screens/capture.sh`; the
source files are the repository's own, Apache-2.0). They are resized, not edited, to three widths (640, 1280, 1920 px) and
three formats (AVIF, WebP, JPEG fallback) by one deterministic script. The page captions them
"Synthetic sample from a development build, rendered offscreen by the scene runner. Added to the repository in <sha>", where the sha
is the commit that last changed the source file (`git log -1 -- <file>`), not the build that rendered it.

Convert (dev time only; CI does not run it; the outputs and `site/images.json` are committed):

```sh
cd website/next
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

The tests (`tests/images.test.ts`) check every source hash, every output hash and this table.
