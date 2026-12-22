import type { Metadata } from 'next';
import Link from 'next/link';
import { PaletteButton } from '@/components/chrome/PaletteButton';
import { PRIMARY_NAV } from '@site/nav.ts';

export const metadata: Metadata = {
  title: { absolute: 'Page not found | Seyal' },
  description: 'This address does not lead to a page on the Seyal website.',
  robots: { index: false, follow: false },
};

export default function NotFound() {
  return (
    <section className="wip">
      <h1>Page not found</h1>
      <p className="lede">This address does not lead to a page on this site.</p>
      <p>
        Search the site with the button below, press <kbd>/</kbd>, or go to one of the main pages:{' '}
        {PRIMARY_NAV.map((l, i) => (
          <span key={l.href}>
            {i > 0 && ', '}
            <Link prefetch={false} href={l.href}>{l.label}</Link>
          </span>
        ))}
        , or the <Link prefetch={false} href="/">home page</Link>.
      </p>
      <div>
        <PaletteButton variant="link" />
      </div>
    </section>
  );
}
