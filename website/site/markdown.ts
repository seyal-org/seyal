// Markdown pipeline for docs and blog (build time, Server Components; no client JS for content).
//   remark-parse, remark-gfm, remark-directive (Starlight asides become <aside class="callout">),
//   remark-rehype + rehype-raw (docs hold a few raw <div class> wrappers), rehype-slug (heading ids equal
//   the ones Starlight produced; checked against a scratch Astro build), rehype-autolink-headings, Shiki.
import type { Element, Nodes, Root as HastRoot } from 'hast';
import type { Parent, PhrasingContent, Root as MdastRoot, RootContent } from 'mdast';
import rehypeAutolinkHeadings from 'rehype-autolink-headings';
import rehypeRaw from 'rehype-raw';
import rehypeSlug from 'rehype-slug';
import rehypeStringify from 'rehype-stringify';
import remarkDirective from 'remark-directive';
import remarkGfm from 'remark-gfm';
import remarkParse from 'remark-parse';
import remarkRehype from 'remark-rehype';
import { unified, type Plugin } from 'unified';
import { visit } from 'unist-util-visit';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { highlight } from './highlight.ts';

export type Heading = { readonly id: string; readonly text: string; readonly depth: number };
export type RenderOptions = {
  /** '' or '/seyal'; prefixed to every root-relative link and image. */
  readonly basePath: string;
  /** Sidebar slugs of docs pages. Root-relative links to these become /docs/<slug>/. */
  readonly docsSlugs: ReadonlySet<string>;
  /** Fail on a root-relative link that ends in '/' but names no docs page (docs: true; blog: false). */
  readonly strictLinks: boolean;
  /** Directory that holds /images/... files, to give images their intrinsic size. */
  readonly publicDir?: string;
};
export type Rendered = { readonly html: string; readonly headings: readonly Heading[] };

const ASIDES = new Set(['note', 'tip', 'caution', 'danger']);
const titleCase = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

type Source = { readonly text: string };

/** :::note[Title] ... ::: becomes an <aside>; any other directive-looking text is restored to the original text. */
const remarkAsides: Plugin<[Source], MdastRoot> = ({ text }) => (tree) => {
  visit(tree, (node, index, parent) => {
    if (node.type !== 'containerDirective' && node.type !== 'leafDirective' && node.type !== 'textDirective') return;
    if (node.type === 'containerDirective') {
      if (!ASIDES.has(node.name)) throw new Error(`unknown container directive :::${node.name} (use note, tip, caution or danger)`);
      const [first, ...rest] = node.children;
      const hasLabel = first?.type === 'paragraph' && first.data?.directiveLabel === true;
      const label: PhrasingContent[] = hasLabel && first?.type === 'paragraph' ? first.children : [];
      const body: RootContent[] = hasLabel ? rest : node.children;
      const plain = label.map((c) => ('value' in c ? String(c.value) : '')).join('') || titleCase(node.name);
      node.data = { hName: 'aside', hProperties: { className: ['callout', `callout-${node.name}`], role: 'note', ariaLabel: plain } };
      node.children = [
        { type: 'paragraph', data: { hName: 'p', hProperties: { className: ['callout-title'], ariaHidden: 'true' } }, children: label.length ? label : [{ type: 'text', value: titleCase(node.name) }] },
        { type: 'blockquote', data: { hName: 'div', hProperties: { className: ['callout-body'] } }, children: body as never },
      ];
      return;
    }
    const start = node.position?.start.offset;
    const end = node.position?.end.offset;
    if (start === undefined || end === undefined || !parent || index === undefined) throw new Error('directive without a source position');
    (parent as Parent).children.splice(index, 1, { type: 'text', value: text.slice(start, end) });
    return index + 1;
  });
};

const textOf = (n: Nodes): string =>
  n.type === 'text' ? n.value : 'children' in n ? n.children.map(textOf).join('') : '';

function pngSize(file: string): { width: number; height: number } | undefined {
  if (!file.endsWith('.png') || !existsSync(file)) return undefined;
  const b = readFileSync(file);
  return b.length > 24 && b.toString('latin1', 1, 4) === 'PNG' ? { width: b.readUInt32BE(16), height: b.readUInt32BE(20) } : undefined;
}

const MAIN_CODE = /^language-(.+)$/;

function rehypeSite(opts: RenderOptions, headings: Heading[]): Plugin<[], HastRoot> {
  return () => async (tree) => {
    const codes: { parent: Element; index: number; code: string; lang: string | undefined }[] = [];
    const wrapTables: { parent: Element | HastRoot; index: number }[] = [];
    visit(tree, 'element', (node: Element, index, parent) => {
      const p = node.properties;
      if (node.tagName === 'h1') throw new Error('Markdown must not contain an h1: the page title is the only h1');
      if (/^h[2-6]$/.test(node.tagName) && typeof p.id === 'string') headings.push({ id: p.id, text: textOf(node).trim(), depth: Number(node.tagName.slice(1)) });
      if (node.tagName === 'a' && typeof p.href === 'string') p.href = rewriteHref(p.href, opts);
      if (node.tagName === 'img') {
        if (typeof p.src === 'string' && p.src.startsWith('/') && !p.src.startsWith('//')) {
          const size = opts.publicDir ? pngSize(join(opts.publicDir, p.src)) : undefined;
          if (size) {
            p.width = size.width;
            p.height = size.height;
          }
          p.src = `${opts.basePath}${p.src}`;
        }
        if (p.alt === undefined) throw new Error(`image ${String(p.src)} has no alt text`);
        p.loading = 'lazy';
        p.decoding = 'async';
      }
      if (node.tagName === 'table' && parent && index !== undefined) wrapTables.push({ parent: parent as Element, index });
      if (node.tagName === 'pre' && parent && index !== undefined) {
        const code = node.children.find((c): c is Element => c.type === 'element' && c.tagName === 'code');
        if (code) {
          const cls = (Array.isArray(code.properties.className) ? code.properties.className : []).map(String);
          const lang = cls.map((c) => MAIN_CODE.exec(c)?.[1]).find(Boolean);
          codes.push({ parent: parent as Element, index, code: textOf(code).replace(/\n$/, ''), lang });
        }
      }
      for (const key of Object.keys(p)) if (key === 'style') throw new Error('style attributes are not allowed in content (CSP style-src self)');
    });
    for (const c of codes) c.parent.children[c.index] = await highlight(c.code, c.lang);
    for (const t of wrapTables.reverse()) {
      const table = t.parent.children[t.index] as Element;
      t.parent.children[t.index] = {
        type: 'element',
        tagName: 'div',
        // Focusable so the keyboard can scroll a wide table. No region role: many tables on a page would repeat one label.
        properties: { className: ['table-scroll'], tabIndex: 0 },
        children: [table],
      };
    }
  };
}

/** Root-relative docs links become BASE + /docs/...; other root-relative paths (images, raw twins) get BASE only. */
export function rewriteHref(href: string, opts: Pick<RenderOptions, 'basePath' | 'docsSlugs' | 'strictLinks'>): string {
  if (!href.startsWith('/') || href.startsWith('//')) return href;
  const cut = href.search(/[#?]/);
  const path = cut < 0 ? href : href.slice(0, cut);
  const rest = cut < 0 ? '' : href.slice(cut);
  if (path === '/' || (path.endsWith('/') && opts.docsSlugs.has(path.slice(1, -1)))) {
    return `${opts.basePath}${path === '/' ? '/docs/' : `/docs${path}`}${rest}`;
  }
  if (path.endsWith('/') && opts.strictLinks && !path.startsWith('/docs/') && !path.startsWith('/images/')) {
    throw new Error(`link ${href} names no docs page`);
  }
  return `${opts.basePath}${href}`;
}

/** Render Markdown to an HTML fragment plus the h2..h6 outline. */
export async function renderMarkdown(markdown: string, opts: RenderOptions): Promise<Rendered> {
  const headings: Heading[] = [];
  const file = await unified()
    .use(remarkParse)
    .use(remarkGfm)
    .use(remarkDirective)
    .use(remarkAsides, { text: markdown })
    .use(remarkRehype, { allowDangerousHtml: true })
    .use(rehypeRaw)
    .use(rehypeSlug)
    .use(rehypeSite(opts, headings))
    .use(rehypeAutolinkHeadings, {
      behavior: 'append',
      // data-pagefind-ignore keeps the '#' out of search results (heading titles).
      properties: { className: ['hanchor'], ariaLabel: 'Link to this section', dataPagefindIgnore: '' },
      // No text inside the link: the '#' is drawn by CSS, so it is never part of a heading's text or search results.
      content: [],
    })
    .use(rehypeStringify)
    .process(markdown);
  return { html: String(file), headings };
}
