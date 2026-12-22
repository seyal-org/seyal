import Link from 'next/link';
import { NavLinks } from './NavLinks';
import { PaletteButton } from './PaletteButton';
import { MotionToggle, ThemeToggle } from './Toggles';
import styles from './TitleBar.module.css';

export function TitleBar() {
  return (
    <header className={styles.bar}>
      <Link prefetch={false} className={styles.brand} href="/" translate="no" aria-label="Seyal home">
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
