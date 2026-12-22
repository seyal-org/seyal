import { PAGES } from '@site/nav.ts';

export type PaletteResult = {
  readonly id: string;
  readonly title: string;
  /** Group label shown beside the title. */
  readonly kind: string;
  readonly href: string;
};

/**
 * A palette search source. Pages are one source; the docs slice adds a Pagefind source with the same
 * shape (async, loaded on first query). `search('')` returns the entries shown before typing.
 */
export type PaletteSource = {
  readonly id: string;
  readonly search: (query: string) => PaletteResult[] | Promise<PaletteResult[]>;
};

export const pagesSource: PaletteSource = {
  id: 'pages',
  search(query) {
    const q = query.trim().toLowerCase();
    return PAGES.filter((p) =>
      q === '' ? p.featured : `${p.title} ${p.keywords.join(' ')}`.toLowerCase().includes(q),
    ).map((p) => ({ id: `page:${p.href}`, title: p.title, kind: 'Page', href: p.href }));
  },
};

export const DEFAULT_SOURCES: readonly PaletteSource[] = [pagesSource];
