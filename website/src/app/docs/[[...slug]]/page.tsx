import type { Metadata } from 'next';
import Link from 'next/link';
import { notFound } from 'next/navigation';
import { JsonLd } from '@/components/JsonLd';
import { Breadcrumbs } from '@/components/content/Breadcrumbs';
import { Prose } from '@/components/content/Prose';
import { CodeCopy } from '@/components/docs/CodeCopy';
import { CopyActions } from '@/components/docs/CopyActions';
import { Sidebar } from '@/components/docs/Sidebar';
import { Toc } from '@/components/docs/Toc';
import { loadEnv } from '@/lib/env';
import { metaOf } from '@/lib/seo';
import { breadcrumbList, techArticle } from '@site/jsonld.ts';
import { docsPage, docsPages } from '@site/docs-content.ts';
import { DOCS_HOME, docsPath, neighbours, rawPath } from '@site/docs-nav.ts';
import { docsCrumbs, editUrl, formatDate, tocOf } from '@site/docs-view.ts';
import { readRendered } from '@site/rendered.ts';
import { REPO_URL } from '@site/nav.ts';
import { lastCommitDate } from '@site/repo.ts';
import styles from '@/components/docs/docs.module.css';

type Params = { slug?: string[] };

export const dynamicParams = false;

export function generateStaticParams(): Params[] {
  return docsPages().map((p) => ({ slug: p.slug === DOCS_HOME ? [] : p.slug.split('/') }));
}

const slugOf = (p: Params): string => (p.slug ?? []).join('/');

export async function generateMetadata({ params }: { params: Promise<Params> }): Promise<Metadata> {
  const slug = slugOf(await params);
  const page = docsPages().find((p) => p.slug === slug);
  if (!page) return {};
  return metaOf({ route: docsPath(slug), title: page.title, description: page.description, ogImage: 'docs', raw: rawPath(slug) });
}

export default async function DocsPage({ params }: { params: Promise<Params> }) {
  const slug = slugOf(await params);
  if (!docsPages().some((p) => p.slug === slug)) notFound();
  const env = loadEnv();
  const page = docsPage(slug);
  const { html, headings } = readRendered('docs', slug, page.body, env.basePath);
  const { prev, next } = neighbours(slug);
  const updated = lastCommitDate(page.file);
  return (
    <div className={styles.docs}>
      <JsonLd
        nodes={(u) => [
          techArticle(u, { title: page.title, description: page.description, route: docsPath(slug), modified: updated }),
          // The visible trail also names the section; sections have no page of their own, so the data lists only linkable steps.
          breadcrumbList(u, slug === '' ? [{ name: 'Docs', route: '/docs/' }] : [{ name: 'Docs', route: '/docs/' }, { name: page.title, route: docsPath(slug) }]),
        ]}
      />
      <Sidebar slug={slug} title={page.title} />
      <article className={styles.article} data-pagefind-body="">
        <div className={styles.top} data-pagefind-ignore="">
          <Breadcrumbs crumbs={docsCrumbs(slug, page.title)} />
          <CopyActions rawPath={`${env.basePath}${rawPath(slug)}`} rawUrl={`${env.siteUrl}${env.basePath}${rawPath(slug)}`} title={page.title} />
        </div>
        <h1>{page.title}</h1>
        <p className="lede">{page.description}</p>
        <Prose html={html} />
        <CodeCopy />
        <footer className={styles.foot} data-pagefind-ignore="">
          {updated && (
            <span>
              Last updated <time dateTime={updated}>{formatDate(updated)}</time>
            </span>
          )}
          <a href={editUrl(REPO_URL, page.source)}>Edit this page on GitHub</a>
          <a href={`${REPO_URL}/blob/main/${page.source}`}>Source: {page.title}</a>
        </footer>
        <nav aria-label="Previous and next pages" className={styles.pager} data-pagefind-ignore="">
          {prev !== undefined && (
            <Link prefetch={false} href={docsPath(prev)} rel="prev">
              <small>Previous</small>
              {docsPage(prev).title}
            </Link>
          )}
          {next !== undefined && (
            <Link prefetch={false} href={docsPath(next)} rel="next" className={styles.next}>
              <small>Next</small>
              {docsPage(next).title}
            </Link>
          )}
        </nav>
      </article>
      <Toc headings={tocOf(headings)} />
    </div>
  );
}
