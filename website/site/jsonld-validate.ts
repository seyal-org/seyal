// Minimal validator for the structured data this site emits: required properties and an allow-list per type,
// so a field nobody meant to publish (offers, price, rating, download URL, an invented property) fails the build.
// The rules mirror what the search engines' structured-data documents require for these types.
import type { JsonNode, JsonValue } from './jsonld.ts';

type Rule = { readonly required: readonly string[]; readonly allowed: readonly string[] };

const COMMON = ['@type', '@id'];
const rule = (required: readonly string[], more: readonly string[] = []): Rule => ({ required, allowed: [...COMMON, ...required, ...more] });

const RULES: Readonly<Record<string, Rule>> = {
  Organization: rule(['name', 'url'], ['logo', 'sameAs']),
  Person: rule(['name']),
  WebSite: rule(['name', 'url'], ['inLanguage', 'publisher']),
  SoftwareApplication: rule(
    ['name', 'applicationCategory', 'operatingSystem'],
    ['description', 'url', 'processorRequirements', 'license', 'softwareVersion', 'publisher'],
  ),
  FAQPage: rule(['mainEntity'], ['url']),
  Question: rule(['name', 'acceptedAnswer']),
  Answer: rule(['text']),
  TechArticle: rule(['headline', 'description', 'mainEntityOfPage'], ['inLanguage', 'dateModified', 'author', 'publisher']),
  BlogPosting: rule(
    ['headline', 'datePublished', 'author', 'mainEntityOfPage'],
    ['description', 'dateModified', 'inLanguage', 'image', 'publisher'],
  ),
  BreadcrumbList: rule(['itemListElement']),
  ListItem: rule(['position', 'name', 'item']),
};

/** Properties that must never appear unless the context allows them. */
const NEVER = ['offers', 'price', 'priceCurrency', 'aggregateRating', 'review', 'downloadUrl', 'installUrl', 'potentialAction'];
const DATE = /^\d{4}-\d{2}-\d{2}(T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2}))?$/;
const URL_PROPS = new Set(['url', 'logo', 'license', 'mainEntityOfPage', 'image', 'item']);

export type JsonLdContext = { readonly publicRelease: boolean };

const isObject = (v: JsonValue | undefined): v is JsonNode => typeof v === 'object' && v !== null && !Array.isArray(v);

function checkNode(node: JsonNode, at: string, ctx: JsonLdContext, out: string[]): void {
  const keys = Object.keys(node);
  if (keys.length === 1 && keys[0] === '@id') return; // reference to a node defined in the graph
  const type = node['@type'];
  if (typeof type !== 'string') return void out.push(`${at}: missing @type`);
  const r = RULES[type];
  if (!r) return void out.push(`${at}: type ${type} is not one this site emits`);
  for (const k of r.required) if (node[k] === undefined || node[k] === '' || (Array.isArray(node[k]) && (node[k] as unknown[]).length === 0)) out.push(`${at}: ${type} lacks ${k}`);
  for (const k of keys) {
    if (NEVER.includes(k)) out.push(`${at}: ${type}.${k} must not be published`);
    else if (!r.allowed.includes(k)) out.push(`${at}: ${type}.${k} is not an allowed property`);
  }
  if (type === 'SoftwareApplication' && node.softwareVersion !== undefined && !ctx.publicRelease) out.push(`${at}: softwareVersion without a public release`);
  for (const [k, v] of Object.entries(node)) {
    if (k.startsWith('@')) continue;
    const here = `${at}.${k}`;
    if (typeof v === 'string' && URL_PROPS.has(k) && !/^https?:\/\/[^\s]+$/.test(v)) out.push(`${here}: not an absolute URL`);
    if ((k === 'datePublished' || k === 'dateModified') && !(typeof v === 'string' && DATE.test(v))) out.push(`${here}: not an ISO date`);
    if (k === 'sameAs' && !(Array.isArray(v) && v.every((x) => typeof x === 'string' && /^https:\/\//.test(x)))) out.push(`${here}: sameAs needs https URLs`);
    if (isObject(v)) checkNode(v, here, ctx, out);
    else if (Array.isArray(v)) v.forEach((x, i) => (isObject(x) ? checkNode(x, `${here}[${i}]`, ctx, out) : undefined));
  }
  if (type === 'BreadcrumbList' && Array.isArray(node.itemListElement)) {
    node.itemListElement.forEach((x, i) => {
      if (isObject(x) && x.position !== i + 1) out.push(`${at}.itemListElement[${i}]: position must be ${i + 1}`);
    });
  }
}

/** Problems of one page's JSON-LD document (empty when valid). */
export function validateJsonLd(doc: unknown, ctx: JsonLdContext): string[] {
  const out: string[] = [];
  if (!isObject(doc as JsonValue)) return ['not a JSON object'];
  const d = doc as JsonNode;
  if (d['@context'] !== 'https://schema.org') out.push('@context must be https://schema.org');
  const graph = d['@graph'];
  if (!Array.isArray(graph) || graph.length === 0) return [...out, '@graph must be a non-empty array'];
  const extra = Object.keys(d).filter((k) => k !== '@context' && k !== '@graph');
  if (extra.length) out.push(`unexpected top-level keys: ${extra.join(', ')}`);
  graph.forEach((n, i) => (isObject(n) ? checkNode(n, `@graph[${i}]`, ctx, out) : out.push(`@graph[${i}]: not an object`)));
  const ids = graph.filter(isObject).map((n) => n['@id']).filter((x): x is string => typeof x === 'string');
  if (new Set(ids).size !== ids.length) out.push('duplicate @id in @graph');
  return out;
}
