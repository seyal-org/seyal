import { loadEnv } from '@/lib/env';
import { graphOf, serializeJsonLd, type JsonNode } from '@site/jsonld.ts';
import type { SiteUrls } from '@site/seo.ts';

/**
 * The page's structured data: one data block (not executed, no client JavaScript, not subject to script-src).
 * Organization and WebSite are always in the graph; `nodes` adds what the page itself shows.
 */
export function JsonLd({ nodes }: { nodes?: (urls: SiteUrls) => readonly JsonNode[] }) {
  const env = loadEnv();
  const urls = { siteUrl: env.siteUrl, basePath: env.basePath };
  return <script type="application/ld+json" dangerouslySetInnerHTML={{ __html: serializeJsonLd(graphOf(urls, nodes ? nodes(urls) : [])) }} />;
}
