import { docTitle } from '@site/docs-content.ts';
import { DOCS_ROOT, sourceLabel, sourceUrl } from '@site/sources.ts';
import styles from './info.module.css';

export function Sources({ paths }: { paths: readonly string[] }) {
  return (
    <p className={styles.srcline}>
      Source:{' '}
      {paths.map((p, i) => (
        <span key={p}>
          {i > 0 && ', '}
          <a href={sourceUrl(p)}>{p.startsWith(DOCS_ROOT) ? docTitle(sourceLabel(p)) : sourceLabel(p)}</a>
        </span>
      ))}
    </p>
  );
}
