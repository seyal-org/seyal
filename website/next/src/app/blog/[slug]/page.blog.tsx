import type { Metadata } from 'next';
import { notFound } from 'next/navigation';
import { JsonLd } from '@/components/JsonLd';
import { Breadcrumbs } from '@/components/content/Breadcrumbs';
import { Prose } from '@/components/content/Prose';
import { loadEnv } from '@/lib/env';
import { metaOf } from '@/lib/seo';
import { blogPosting, breadcrumbList } from '@site/jsonld.ts';
import { blogPosts } from '@site/blog-content.ts';
import { formatDate } from '@site/docs-view.ts';
import { readRendered } from '@site/rendered.ts';
import { REPO_URL } from '@site/nav.ts';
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
  return metaOf({
    route: `/blog/${post.slug}/`,
    title: post.title,
    description: post.description,
    ogImage: 'blog',
    ogType: 'article',
    published: post.date,
    modified: post.updated ?? post.date,
    author: post.author,
  });
}

export default async function BlogPost({ params }: { params: Promise<Params> }) {
  const { slug } = await params;
  const post = blogPosts().find((p) => p.slug === slug);
  if (!post) notFound();
  const env = loadEnv();
  const { html } = readRendered('blog', post.slug, post.body, env.basePath);
  return (
    <article className={`${styles.wrap} ${styles.post}`}>
      <JsonLd
        nodes={(u) => [
          blogPosting(u, post),
          breadcrumbList(u, [{ name: 'Blog', route: '/blog/' }, { name: post.title, route: `/blog/${post.slug}/` }]),
        ]}
      />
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
      <p className={styles.pin}>
        Checked against commit <a href={`${REPO_URL}/commit/${post.checked_at}`}>{post.checked_at.slice(0, 9)}</a>
      </p>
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
