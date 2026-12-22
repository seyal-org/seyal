import type { Heading } from '@site/markdown.ts';
import { TocSpy } from './TocSpy';
import styles from './docs.module.css';

/** "On this page": h2 and h3 of the article, as plain anchor links. */
export function Toc({ headings }: { readonly headings: readonly Heading[] }) {
  if (headings.length === 0) return null;
  return (
    <aside className={`${styles.card} ${styles.toc}`} aria-label="On this page" id="toc">
      <p className={styles.gl}>On this page</p>
      <ul>
        {headings.map((h) => (
          <li key={h.id} className={h.depth === 3 ? styles.d3 : undefined}>
            <a href={`#${h.id}`}>{h.text}</a>
          </li>
        ))}
      </ul>
      <TocSpy target="toc" />
    </aside>
  );
}
