'use client';

import Link from 'next/link';
import { usePathname } from 'next/navigation';
import { PRIMARY_NAV, isCurrent } from '@site/nav.ts';
import styles from './TitleBar.module.css';

export function NavLinks() {
  const pathname = usePathname();
  return (
    <nav aria-label="Primary" className={styles.links}>
      {PRIMARY_NAV.map((l) => (
        <Link prefetch={false} key={l.href} href={l.href} aria-current={isCurrent(pathname, l.href) ? 'page' : undefined}>
          {l.label}
        </Link>
      ))}
    </nav>
  );
}
