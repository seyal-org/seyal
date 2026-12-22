// Structured data (schema.org JSON-LD), built from the typed registries only. One <script type="application/ld+json">
// per page holds one @graph. Rules (PRODUCTION-PLAN 6b): nothing the page does not show, no offers, price,
// rating or download URL, `softwareVersion` only while a public release exists, no SearchAction (the site's
// search is a palette, not a URL). `validateJsonLd` (site/jsonld-validate.ts) checks every graph built here.
import { OG_IMAGES } from './og.ts';
import { LICENSE_URL, REPO_URL } from './nav.ts';
import type { Release } from './releases-schema.ts';
import { isPublic } from './releases-schema.ts';
import { absoluteUrl, type SiteUrls } from './seo.ts';

export type JsonValue = string | number | boolean | null | readonly JsonValue[] | { readonly [k: string]: JsonValue };
export type JsonNode = { readonly [k: string]: JsonValue };

const id = (u: SiteUrls, fragment: string): string => `${absoluteUrl(u, '/')}#${fragment}`;
const ref = (u: SiteUrls, fragment: string): JsonNode => ({ '@id': id(u, fragment) });

export function organization(u: SiteUrls): JsonNode {
  return {
    '@type': 'Organization',
    '@id': id(u, 'organization'),
    name: 'Seyal',
    url: absoluteUrl(u, '/'),
    logo: absoluteUrl(u, '/icon-512.png'),
    sameAs: [REPO_URL],
  };
}

export function website(u: SiteUrls): JsonNode {
  return { '@type': 'WebSite', '@id': id(u, 'website'), name: 'Seyal', url: absoluteUrl(u, '/'), inLanguage: 'en', publisher: ref(u, 'organization') };
}

export function softwareApplication(u: SiteUrls, releases: readonly Release[]): JsonNode {
  const pub = releases.find(isPublic);
  return {
    '@type': 'SoftwareApplication',
    '@id': id(u, 'software'),
    name: 'Seyal',
    description: 'A native terminal for Apple Silicon Macs. Shells, coding agents and test runs live in a local background service.',
    url: absoluteUrl(u, '/'),
    applicationCategory: 'DeveloperApplication',
    operatingSystem: 'macOS',
    processorRequirements: 'Apple Silicon',
    license: LICENSE_URL,
    ...(pub ? { softwareVersion: pub.tag } : {}),
    publisher: ref(u, 'organization'),
  };
}

export type Crumb = { readonly name: string; readonly route: string };

export function breadcrumbList(u: SiteUrls, crumbs: readonly Crumb[]): JsonNode {
  return {
    '@type': 'BreadcrumbList',
    itemListElement: crumbs.map((c, i) => ({ '@type': 'ListItem', position: i + 1, name: c.name, item: absoluteUrl(u, c.route) })),
  };
}

/** Visible FAQ text: backticks mark code in the registry and render as <code>, so the text has none. */
export const plainText = (s: string): string => s.replace(/`/g, '');

export function faqPage(u: SiteUrls, items: readonly { readonly question: string; readonly answer: string }[]): JsonNode {
  return {
    '@type': 'FAQPage',
    url: absoluteUrl(u, '/faq/'),
    mainEntity: items.map((q) => ({ '@type': 'Question', name: q.question, acceptedAnswer: { '@type': 'Answer', text: plainText(q.answer) } })),
  };
}

/** ISO 8601 date-time in UTC (`Z`), whatever offset the source carried (git commit dates have the committer's). */
export const toUtc = (iso: string): string => new Date(iso).toISOString().replace(/\.\d{3}Z$/, 'Z');

export type ArticleInput = { readonly title: string; readonly description: string; readonly route: string; readonly modified?: string | undefined };

export function techArticle(u: SiteUrls, a: ArticleInput): JsonNode {
  return {
    '@type': 'TechArticle',
    headline: a.title,
    description: a.description,
    mainEntityOfPage: absoluteUrl(u, a.route),
    inLanguage: 'en',
    ...(a.modified !== undefined ? { dateModified: toUtc(a.modified) } : {}),
    author: ref(u, 'organization'),
    publisher: ref(u, 'organization'),
  };
}

export type PostInput = {
  readonly slug: string;
  readonly title: string;
  readonly description: string;
  readonly date: string;
  readonly updated?: string | undefined;
  readonly author: string;
};

export const DEFAULT_AUTHOR = 'Seyal maintainers';

export function blogPosting(u: SiteUrls, p: PostInput): JsonNode {
  return {
    '@type': 'BlogPosting',
    headline: p.title,
    description: p.description,
    mainEntityOfPage: absoluteUrl(u, `/blog/${p.slug}/`),
    datePublished: p.date,
    dateModified: p.updated ?? p.date,
    inLanguage: 'en',
    image: absoluteUrl(u, OG_IMAGES.blog.path),
    author: p.author === DEFAULT_AUTHOR ? ref(u, 'organization') : { '@type': 'Person', name: p.author },
    publisher: ref(u, 'organization'),
  };
}

/** The one graph of a page: the site entities plus what the page itself adds. */
export function graphOf(u: SiteUrls, extra: readonly JsonNode[]): JsonNode {
  return { '@context': 'https://schema.org', '@graph': [organization(u), website(u), ...extra] };
}

/** Serialised for a <script> element: `<` and the line separators are escaped so the data cannot end the element. */
export function serializeJsonLd(data: JsonNode): string {
  return JSON.stringify(data).replace(/</g, '\\u003c').replace(/\u2028/g, '\\u2028').replace(/\u2029/g, '\\u2029');
}
