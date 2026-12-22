// Atom 1.0 feed (RFC 4287) for the blog. Pure string builder; the route handler feeds it.
import type { BlogPost } from './blog-content.ts';

const esc = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

export type FeedInput = {
  readonly siteUrl: string;
  readonly basePath: string;
  readonly posts: readonly BlogPost[];
  /** `updated` per slug; defaults to the post's own `updated` or date. */
  readonly updatedOf?: (p: BlogPost) => string;
};

const stamp = (date: string) => `${date}T00:00:00Z`;

export function atomFeed(i: FeedInput): string {
  const root = `${i.siteUrl}${i.basePath}`;
  const updatedOf = i.updatedOf ?? ((p: BlogPost) => p.updated ?? p.date);
  const newest = i.posts.map(updatedOf).sort().at(-1) ?? '1970-01-01';
  const entries = i.posts.map((p) => {
    const url = `${root}/blog/${p.slug}/`;
    return [
      '  <entry>',
      `    <title>${esc(p.title)}</title>`,
      `    <link rel="alternate" type="text/html" href="${esc(url)}"/>`,
      `    <id>${esc(url)}</id>`,
      `    <published>${stamp(p.date)}</published>`,
      `    <updated>${stamp(updatedOf(p))}</updated>`,
      `    <author><name>${esc(p.author)}</name></author>`,
      ...p.tags.map((t) => `    <category term="${esc(t)}"/>`),
      `    <summary>${esc(p.description)}</summary>`,
      '  </entry>',
    ].join('\n');
  });
  return [
    '<?xml version="1.0" encoding="utf-8"?>',
    '<feed xmlns="http://www.w3.org/2005/Atom">',
    '  <title>Seyal blog</title>',
    `  <link rel="alternate" type="text/html" href="${esc(`${root}/blog/`)}"/>`,
    `  <link rel="self" type="application/atom+xml" href="${esc(`${root}/blog/feed.xml`)}"/>`,
    `  <id>${esc(`${root}/blog/`)}</id>`,
    `  <updated>${stamp(newest)}</updated>`,
    ...entries,
    '</feed>',
    '',
  ].join('\n');
}
