import type { Metadata } from 'next';
import { notFound } from 'next/navigation';
import { Breadcrumbs } from '@/components/content/Breadcrumbs';
import { Prose } from '@/components/content/Prose';
import { loadEnv } from '@/lib/env';
import { blogPosts } from '@site/blog-content.ts';
import { formatDate } from '@site/docs-view.ts';
import { readRendered } from '@site/rendered.ts';
import { REPO_URL } from '@site/nav.ts';
import { RELEASE_PIN, describeBuild } from '@site/release-pin.ts';
import styles from '@/components/blog/blog.module.css';

type Params = { slug: string };

export const dynamicParams = false;

export function generateStaticParams(): Params[] {
  return blogPosts().map((p) => ({ slug: p.slug }));
}

export async function generateMetadata({ params }: { params: Promise<Params> }): Promise<Metadata> {
  const { slug } = await params;
  const post = blogPosts().find((p) => p.slug === slug);
  if (!post) return {};
  const env = loadEnv();
  return {
    title: post.title,
    description: post.description,
    authors: [{ name: post.author }],
    alternates: {
      canonical: `${env.siteUrl}${env.basePath}/blog/${post.slug}/`,
      types: { 'application/atom+xml': `${env.basePath}/blog/feed.xml` },
    },
  };
}

export default async function BlogPost({ params }: { params: Promise<Params> }) {
  const { slug } = await params;
  const post = blogPosts().find((p) => p.slug === slug);
  if (!post) notFound();
  const env = loadEnv();
  const { html } = readRendered('blog', post.slug, post.body, env.basePath);
  const build = describeBuild(RELEASE_PIN);
  return (
    <article className={`${styles.wrap} ${styles.post}`}>
      <Breadcrumbs crumbs={[{ label: 'Blog', href: '/blog/' }, { label: post.title }]} />
      <h1>{post.title}</h1>
      <p className={styles.byline}>
        {post.author} · <time dateTime={post.date}>{formatDate(post.date)}</time>
        {post.updated && (
          <>
            {' '}
            · updated <time dateTime={post.updated}>{formatDate(post.updated)}</time>
          </>
        )}{' '}
        · {post.tags.join(', ')}
      </p>
      <p className={styles.pin}>Describes build: {build.label}</p>
      <Prose html={html} />
      <section className={styles.sources} aria-labelledby="sources">
        <h2 id="sources">Sources</h2>
        <ul>
          {post.sources.map((s) => (
            <li key={s}>
              <a href={`${REPO_URL}/blob/main/${s}`}>
                <code>{s}</code>
              </a>
            </li>
          ))}
        </ul>
      </section>
    </article>
  );
}
