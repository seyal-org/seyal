import Image from 'next/image';
import Link from 'next/link';
import { loadEnv } from '@/lib/env';
import { NavLinks } from './NavLinks';
import { PaletteButton } from './PaletteButton';
import { MotionToggle, ThemeToggle } from './Toggles';
import styles from './TitleBar.module.css';

export function TitleBar() {
  const { basePath } = loadEnv();
  return (
    <header className={styles.bar}>
      <Link prefetch={false} className={styles.brand} href="/" translate="no" aria-label="Seyal home">
        <Image src={`${basePath}/icon.svg`} alt="" width={24} height={24} />
        seyal
      </Link>
      <NavLinks />
      <div className={styles.tools}>
        <PaletteButton />
        <ThemeToggle />
        <MotionToggle />
      </div>
    </header>
  );
}
