// Page metadata from one typed helper. Every route's <title>, description, canonical, robots, Open Graph and
// Twitter tags, theme colour and alternate links (the Markdown twin, the feed) come out of `pageMetadata`;
// nothing else in the app writes them. Canonicals are SITE_URL + BASE_PATH + route, always with a trailing slash.
import type { Metadata } from 'next';
import { BLOG_ENABLED } from './flags.ts';
import { OG_HEIGHT, OG_IMAGES, OG_WIDTH, type OgId } from './og.ts';
import { PRODUCT_DESCRIPTION } from './product.ts';

export const SITE_NAME = 'Seyal';
export const TITLE_MAX = 60;
export const DESCRIPTION_MIN = 50;
export const DESCRIPTION_MAX = 160;

/** `Page | Seyal`, or the page title alone when the suffix would pass the length limit. */
export function fullTitle(title: string): string {
  const withSuffix = `${title} | ${SITE_NAME}`;
  return withSuffix.length <= TITLE_MAX ? withSuffix : title;
}

export type SiteUrls = { readonly siteUrl: string; readonly basePath: string };

/** Absolute URL of a site path ('/docs/', '/raw/x.md', '/og/default.png'). */
export const absoluteUrl = (u: SiteUrls, path: string): string => `${u.siteUrl}${u.basePath}${path}`;

export type PageSeo = {
  /** Route with leading and trailing slash ('/' for the home page). */
  readonly route: string;
  /** Page title without the site name; `absoluteTitle` replaces the whole title (home). */
  readonly title: string;
  readonly absoluteTitle?: boolean;
  readonly description: string;
  readonly ogImage?: OgId;
  readonly ogType?: 'website' | 'article';
  /** Site path of the page's Markdown twin, if it has one. */
  readonly raw?: string;
  /** Article details for Open Graph. */
  readonly published?: string;
  readonly modified?: string;
  readonly author?: string;
};

/** The registry of marketing pages. Docs and blog pages take title and description from their own frontmatter. */
export const MARKETING_SEO: Readonly<Record<string, Omit<PageSeo, 'route'>>> = {
  '/': {
    title: 'Seyal: a native terminal for Apple Silicon Macs',
    absoluteTitle: true,
    description:
      PRODUCT_DESCRIPTION,
    raw: '/raw/home.md',
  },
  '/features/': {
    title: 'Features',
    description:
      'What Seyal does, with a status chip on every feature (Development build or Experimental) and a link to the docs page it comes from.',
    raw: '/raw/features.md',
  },
  '/download/': {
    title: 'Download',
    description:
      'Seyal is a native terminal for Apple Silicon Macs. Check whether a public release exists, how to verify it, or how to build from source.',
    raw: '/raw/download.md',
  },
  '/security/': {
    title: 'Security and privacy',
    description:
      'What Seyal protects, what it does not, and how to report a vulnerability. Every point links to the document it comes from.',
    raw: '/raw/security.md',
  },
  '/faq/': {
    title: 'FAQ',
    description:
      'Questions about Seyal answered from its documentation: platforms, agents, sessions, security, scripting and updates.',
    raw: '/raw/faq.md',
  },
  '/about/': {
    title: 'About',
    description:
      'Seyal is open source under the Apache License 2.0, written in Rust. How it is built, where its name comes from, how to contribute.',
    raw: '/raw/about.md',
  },
  '/privacy/': {
    title: 'Privacy',
    description: 'What the Seyal app and this website collect: the app collects nothing, and this website does not count visits.',
    raw: '/raw/privacy.md',
  },
  '/changelog/': {
    title: 'Changelog',
    description: 'Seyal release tags and their states, generated at build time, with the planned work that has no release yet.',
  },
  ...(BLOG_ENABLED
    ? {
        '/blog/': {
          title: 'Blog',
          description: 'How Seyal works, written from the repository documents and tests. Every post names its sources.',
        },
      }
    : {}),
};

/** Location of the blog feed (site path). */
export const FEED_PATH = '/blog/feed.xml';

export function pageSeo(route: string, override: Partial<Pick<PageSeo, 'description'>> = {}): PageSeo {
  const entry = MARKETING_SEO[route];
  if (!entry) throw new Error(`no SEO entry for ${route}`);
  return { route, ...entry, ...override };
}

/** Next metadata for one page. Pure: the URLs come in as arguments. */
export function pageMetadata(seo: PageSeo, urls: SiteUrls): Metadata {
  const title = seo.absoluteTitle === true ? seo.title : fullTitle(seo.title);
  const og = OG_IMAGES[seo.ogImage ?? 'default'];
  const canonical = absoluteUrl(urls, seo.route);
  const image = { url: absoluteUrl(urls, og.path), width: OG_WIDTH, height: OG_HEIGHT, alt: og.alt };
  const types: Record<string, string> = BLOG_ENABLED ? { 'application/atom+xml': absoluteUrl(urls, FEED_PATH) } : {};
  if (seo.raw !== undefined) types['text/markdown'] = absoluteUrl(urls, seo.raw);
  return {
    title: { absolute: title },
    description: seo.description,
    ...(seo.author !== undefined ? { authors: [{ name: seo.author }] } : {}),
    alternates: { canonical, types },
    robots: { index: true, follow: true },
    openGraph: {
      title,
      description: seo.description,
      url: canonical,
      siteName: SITE_NAME,
      locale: 'en',
      type: seo.ogType ?? 'website',
      images: [image],
      ...(seo.ogType === 'article' && seo.published !== undefined
        ? { publishedTime: seo.published, ...(seo.modified !== undefined ? { modifiedTime: seo.modified } : {}) }
        : {}),
    },
    twitter: { card: 'summary_large_image', title, description: seo.description, images: [{ url: image.url, alt: og.alt }] },
  };
}
