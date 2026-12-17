// Markdown pages link with root-relative paths such as /start/install/. Astro adds the site's base path
// to the links it generates but not to links written in Markdown, so a site served under /seyal/ would
// send them to the wrong place. After the build, prefix every root-relative href and src that does not
// already carry the base. It reads and writes the built HTML only and needs no dependency.
import { readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

export function prefixBase(html, base) {
  const prefix = base.replace(/\/+$/, '');
  if (!prefix) return html;
  return html.replace(/\b(href|src)="(\/(?!\/)[^"]*)"/g, (match, attr, value) =>
    value === prefix || value.startsWith(`${prefix}/`) ? match : `${attr}="${prefix}${value}"`,
  );
}

const walk = (dir) =>
  readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    return statSync(path).isDirectory() ? walk(path) : [path];
  });

export function baseLinks({ base }) {
  return {
    name: 'seyal-base-links',
    hooks: {
      'astro:build:done': ({ dir }) => {
        for (const file of walk(fileURLToPath(dir)).filter((f) => f.endsWith('.html'))) {
          const html = readFileSync(file, 'utf8');
          const fixed = prefixBase(html, base);
          if (fixed !== html) writeFileSync(file, fixed);
        }
      },
    },
  };
}
