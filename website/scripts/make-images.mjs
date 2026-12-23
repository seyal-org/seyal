// Dev-time image pipeline: docs/screens scene captures (3840x2160 PNG) -> AVIF, WebP and JPEG at three widths
// for the Home page, plus site/images.json (sha256 of every source, size of every output) that the page and
// the tests read. Output is committed; CI does not run this. Run from website:
//   node scripts/make-images.mjs          (rewrite)     node scripts/make-images.mjs --check   (verify, no writes)
// Needs sharp, a pinned devDependency (0.35.6; its LGPL libvips binaries are covered by
// scripts/npm-license-exceptions.toml). It is loaded only here, never by the site build, and nothing ships to
// browsers. Encoders run single-threaded settings
// with fixed quality, so the same inputs give the same bytes with the pinned sharp version.
import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, writeFileSync, existsSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..'); // website
const repo = join(root, '..');
const outDir = join(root, 'public', 'images', 'app');
const manifestPath = join(root, 'site', 'images.json');

/** Source captures. `commit` is the last commit that changed the file (git log -1 -- <file>). */
const SOURCES = [
  {
    id: 'activity-sidebar',
    file: 'docs/screens/26-activity-sidebar.png',
    commit: '5495162dd',
  },
  {
    id: 'tabs-agent',
    file: 'docs/screens/09-tabs-agent.png',
    commit: '5495162dd',
  },
  {
    id: 'light-theme',
    file: 'docs/screens/11-light-theme.png',
    commit: '5495162dd',
  },
  {
    id: 'approval-toast',
    file: 'docs/screens/07-approval-toast.png',
    commit: '5495162dd',
  },
  {
    id: 'session-switcher',
    file: 'docs/screens/25-session-switcher.png',
    commit: '5495162dd',
  },
  {
    id: 'split-right',
    file: 'docs/screens/03-split-right.png',
    commit: '5495162dd',
  },
  {
    id: 'palette-pane',
    file: 'docs/screens/05-palette-pane.png',
    commit: '5495162dd',
  },
  {
    id: 'zoomed',
    file: 'docs/screens/21-zoomed.png',
    commit: '5495162dd',
  },
  {
    id: 'handover-idle',
    file: 'docs/screens/40-handover-idle.png',
    commit: 'b17bdb78d',
  },
  {
    id: 'handover-working',
    file: 'docs/screens/41-handover-working.png',
    commit: 'b17bdb78d',
  },
  {
    id: 'handover-done',
    file: 'docs/screens/42-handover-done.png',
    commit: 'b17bdb78d',
  },
  {
    id: 'approval-ask',
    file: 'docs/screens/43-approval-ask.png',
    commit: 'b17bdb78d',
  },
  {
    id: 'approval-allowed',
    file: 'docs/screens/44-approval-allowed.png',
    commit: 'b17bdb78d',
  },
];
const WIDTHS = [640, 1280, 1920];
const FORMATS = [
  ['avif', { quality: 70, effort: 6, chromaSubsampling: '4:4:4' }, 'avif'],
  ['webp', { quality: 88, effort: 6, smartSubsample: true }, 'webp'],
  ['jpeg', { quality: 84, mozjpeg: true, chromaSubsampling: '4:4:4' }, 'jpg'],
];

let sharp;
try {
  sharp = (await import('sharp')).default;
} catch {
  console.error(
    "sharp is not installed. Run `npm ci` in website.",
  );
  process.exit(1);
}
sharp.concurrency(1);

const check = process.argv.includes('--check');
const sha = (buf) => createHash('sha256').update(buf).digest('hex');
mkdirSync(outDir, { recursive: true });

const manifest = {
  generator: 'website/scripts/make-images.mjs',
  sharp: sharp.versions.sharp,
  widths: WIDTHS,
  images: [],
};
let drift = 0;
for (const src of SOURCES) {
  const input = readFileSync(join(repo, src.file));
  const meta = await sharp(input).metadata();
  const entry = {
    id: src.id,
    source: src.file,
    commit: src.commit,
    sourceSha256: sha(input),
    sourceWidth: meta.width,
    sourceHeight: meta.height,
    variants: [],
  };
  for (const w of WIDTHS) {
    const h = Math.round((w * meta.height) / meta.width);
    for (const [fmt, opts, ext] of FORMATS) {
      const name = `${src.id}-${w}.${ext}`;
      const buf = await sharp(input).resize(w, h, { kernel: 'lanczos3' })[fmt](opts).toBuffer();
      const path = join(outDir, name);
      if (check) {
        if (!existsSync(path) || sha(readFileSync(path)) !== sha(buf)) {
          console.error(`differs: ${name}`);
          drift++;
        }
      } else {
        writeFileSync(path, buf);
      }
      entry.variants.push({
        file: name,
        format: ext,
        width: w,
        height: h,
        bytes: buf.length,
        sha256: sha(buf),
      });
    }
  }
  manifest.images.push(entry);
}
const json = `${JSON.stringify(manifest, null, 2)}\n`;
if (check) {
  if (!existsSync(manifestPath) || readFileSync(manifestPath, 'utf8') !== json) {
    console.error('differs: site/images.json');
    drift++;
  }
  console.log(drift ? `${drift} file(s) differ` : 'images match');
  process.exit(drift ? 1 : 0);
}
writeFileSync(manifestPath, json);
console.log(`wrote ${manifest.images.length * WIDTHS.length * FORMATS.length} files and site/images.json`);
