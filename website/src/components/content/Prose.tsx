import styles from './prose.module.css';

/**
 * Pre-rendered Markdown. The HTML comes from `site/markdown.ts` at build time from files in this repository,
 * never from users, and ships no client JavaScript.
 */
export function Prose({ html }: { readonly html: string }) {
  return <div className={styles.prose} dangerouslySetInnerHTML={{ __html: html }} />;
}
