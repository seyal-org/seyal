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

| `public/images/features/*.jpg` (8 files) | `node website/next/scripts/make-feature-images.mjs` (macOS `sips`, no npm dependency) | Scene-runner captures from `docs/screens/` (`26-activity-sidebar`, `07-approval-toast`, `09-tabs-agent`, `25-session-switcher`, `03-split-right`, `05-palette-pane`, `21-zoomed`, `11-light-theme`; last changed at `5495162dd`), scaled to 1600 px wide and compressed to JPEG quality 70. Unretouched. Synthetic content. Captioned on `/features/` as a synthetic sample from the offscreen scene runner. No AVIF or WebP yet: neither encoder is installed here, so there is no `<picture>` fallback chain. |

Not yet generated: the per-page Open Graph images and the Home screenshots (slice 4 and slice 8).
