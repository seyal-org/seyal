import type { Metadata } from 'next';
import { pageMetadata, pageSeo, type PageSeo, type SiteUrls } from '@site/seo.ts';
import { loadEnv } from './env';

export const siteUrls = (): SiteUrls => {
  const env = loadEnv();
  return { siteUrl: env.siteUrl, basePath: env.basePath };
};

/** Metadata of a marketing page from the registry in site/seo.ts. */
export const metaFor = (route: string, override: Partial<Pick<PageSeo, 'description'>> = {}): Metadata => pageMetadata(pageSeo(route, override), siteUrls());

/** Metadata of a page whose title and description come from frontmatter. */
export const metaOf = (seo: PageSeo): Metadata => pageMetadata(seo, siteUrls());
