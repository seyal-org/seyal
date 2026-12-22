import type { Metadata } from 'next';
import Link from 'next/link';
import { Breadcrumbs } from '@/components/content/Breadcrumbs';
import { loadEnv } from '@/lib/env';
import { blogPosts } from '@site/blog-content.ts';
import { formatDate } from '@site/docs-view.ts';
import styles from '@/components/blog/blog.module.css';

export const metadata: Metadata = {
  title: 'Blog',
  description: 'How Seyal works, written from the repository documents and tests. Every post names its sources.',
  alternates: { types: { 'application/atom+xml': `${loadEnv().basePath}/blog/feed.xml` } },
};

export default function BlogIndex() {
  const [featured, ...rest] = blogPosts();
  return (
    <div className={styles.wrap}>
      <Breadcrumbs crumbs={[{ label: 'Blog' }]} />
      <h1>Blog</h1>
      <p className={styles.lead}>
        How Seyal works, written from the repository documents and tests. Every post lists its sources. <a href={`${loadEnv().basePath}/blog/feed.xml`}>Atom feed</a>
      </p>
      {featured ? (
        <article className={`${styles.card} ${styles.featured}`}>
          <p className={styles.meta}>
            Latest · <time dateTime={featured.date}>{formatDate(featured.date)}</time> · {featured.tags.join(', ')}
          </p>
          <h2>
            <Link href={`/blog/${featured.slug}/`}>{featured.title}</Link>
          </h2>
          <p>{featured.description}</p>
        </article>
      ) : (
        <p>No posts yet.</p>
      )}
      {rest.length > 0 && (
        <ul className={styles.list} aria-label="Earlier posts">
          {rest.map((p) => (
            <li key={p.slug} className={styles.card}>
              <p className={styles.meta}>
                <time dateTime={p.date}>{formatDate(p.date)}</time> · {p.tags.join(', ')}
              </p>
              <h2>
                <Link href={`/blog/${p.slug}/`}>{p.title}</Link>
              </h2>
              <p>{p.description}</p>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
