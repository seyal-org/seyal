import { describe, expect, it } from 'vitest';
import { blogPosts } from '@site/blog-content.ts';
import { FAQ, answerFor } from '@site/faq.ts';
import { toUtc, blogPosting, breadcrumbList, faqPage, graphOf, plainText, serializeJsonLd, softwareApplication, techArticle } from '@site/jsonld.ts';
import { validateJsonLd } from '@site/jsonld-validate.ts';
import type { Release } from '@site/releases-schema.ts';

const u = { siteUrl: 'https://example.org', basePath: '/seyal' };
const none: Release[] = [{ tag: 'v2026.12.16', date: '2026-12-16', commit: 'abc1234', state: 'withdrawn' }];
const beta: Release[] = [{ tag: 'v2027.01.05', date: '2027-01-05', commit: 'abc1234', state: 'beta' }, ...none];

describe('JSON-LD builders', () => {
  it('home and download: SoftwareApplication has no offers and a version only for a public release', () => {
    const a = softwareApplication(u, none);
    expect(a).not.toHaveProperty('softwareVersion');
    for (const k of ['offers', 'aggregateRating', 'downloadUrl', 'price']) expect(a).not.toHaveProperty(k);
    expect(a.operatingSystem).toBe('macOS');
    expect(validateJsonLd(graphOf(u, [a]), { publicRelease: false })).toEqual([]);
    expect(softwareApplication(u, beta).softwareVersion).toBe('v2027.01.05');
    expect(validateJsonLd(graphOf(u, [softwareApplication(u, beta)]), { publicRelease: true })).toEqual([]);
  });
  it('softwareVersion names the stable release while a newer beta exists', () => {
    const entry = (tag: string, date: string, state: 'beta' | 'stable') => ({ tag, date, commit: 'abcdef012', state });
    const both = [entry('v1.1.0-beta.1', '2027-01-02', 'beta'), entry('v1.0.0', '2027-01-01', 'stable')];
    expect(softwareApplication(u, both).softwareVersion).toBe('v1.0.0');
  });
  it('softwareVersion without a public release is rejected', () => {
    expect(validateJsonLd(graphOf(u, [softwareApplication(u, beta)]), { publicRelease: false }).join()).toMatch(/softwareVersion without a public release/);
  });
  it('FAQPage answers are the visible answers', () => {
    const items = FAQ.map((f) => ({ question: f.question, answer: answerFor(f, 'no-public-release') }));
    const g = graphOf(u, [faqPage(u, items)]);
    expect(validateJsonLd(g, { publicRelease: false })).toEqual([]);
    const q = (faqPage(u, items).mainEntity as { acceptedAnswer: { text: string } }[]).map((m) => m.acceptedAnswer.text);
    expect(q).toEqual(items.map((i) => plainText(i.answer)));
    expect(q.join('')).not.toContain('`');
  });
  it('docs and blog graphs validate', () => {
    const post = blogPosts()[0];
    if (!post) throw new Error('no blog post');
    const g = graphOf(u, [
      blogPosting(u, post),
      breadcrumbList(u, [{ name: 'Blog', route: '/blog/' }, { name: post.title, route: `/blog/${post.slug}/` }]),
      techArticle(u, { title: 'T', description: 'D', route: '/docs/x/', modified: '2026-12-22T10:00:00+00:00' }),
    ]);
    expect(validateJsonLd(g, { publicRelease: false })).toEqual([]);
  });
  it('dateModified is UTC', () => {
    expect(toUtc('2026-12-22T23:30:00+05:30')).toBe('2026-12-22T18:00:00Z');
    expect((techArticle(u, { title: 'T', description: 'D', route: '/docs/x/', modified: '2026-12-22T23:30:00+05:30' }) as { dateModified: string }).dateModified).toBe('2026-12-22T18:00:00Z');
  });
  it('has no SearchAction', () => {
    expect(serializeJsonLd(graphOf(u, []))).not.toMatch(/SearchAction|potentialAction/);
  });
  it('escapes markup so the data cannot end its script element', () => {
    const s = serializeJsonLd(graphOf(u, [{ '@type': 'Organization', name: '</script><b>', url: 'https://example.org/' }]));
    expect(s).not.toContain('</script>');
    expect(JSON.parse(s)['@graph'].at(-1).name).toBe('</script><b>');
  });
});

describe('JSON-LD validator rejects', () => {
  const ok = { publicRelease: false };
  const bad = (n: Record<string, unknown>) => validateJsonLd({ '@context': 'https://schema.org', '@graph': [n] }, ok);
  it('invented, forbidden and missing fields', () => {
    expect(bad({ '@type': 'Organization', name: 'x', url: 'https://x.org/', foo: 1 }).join()).toMatch(/foo is not an allowed property/);
    expect(bad({ '@type': 'SoftwareApplication', name: 'x', applicationCategory: 'A', operatingSystem: 'macOS', offers: { price: 0 } }).join()).toMatch(/offers must not be published/);
    expect(bad({ '@type': 'SoftwareApplication', name: 'x', applicationCategory: 'A', operatingSystem: 'macOS', aggregateRating: {} }).join()).toMatch(/aggregateRating/);
    expect(bad({ '@type': 'Organization', name: 'x' }).join()).toMatch(/lacks url/);
    expect(bad({ '@type': 'Movie' }).join()).toMatch(/not one this site emits/);
    expect(bad({ '@type': 'BlogPosting', headline: 'h', datePublished: 'yesterday', author: { '@id': 'a' }, mainEntityOfPage: 'https://x.org/' }).join()).toMatch(/not an ISO date/);
    expect(validateJsonLd({ '@graph': [] }, ok).join()).toMatch(/@context/);
  });
});
