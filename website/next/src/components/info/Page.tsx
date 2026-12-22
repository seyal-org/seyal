import type { ReactNode } from 'react';
import styles from './info.module.css';

export function Page({ children }: { children: ReactNode }) {
  return <div className={styles.page}>{children}</div>;
}
