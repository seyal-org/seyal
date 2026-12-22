import type { ReactNode } from 'react';
import styles from './info.module.css';

export function PageHead({ title, sub, children }: { title: string; sub: string; children: ReactNode }) {
  return (
    <header className={`${styles.card} ${styles.pagehead}`}>
      <h1>
        {title}
        <span>{sub}</span>
      </h1>
      <p>{children}</p>
    </header>
  );
}
