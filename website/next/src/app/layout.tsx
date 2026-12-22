import type { Metadata, Viewport } from 'next';
import type { ReactNode } from 'react';
import { loadEnv } from '@/lib/env';
import './globals.css';

const env = loadEnv();

export const metadata: Metadata = {
  metadataBase: new URL(env.siteUrl),
  title: 'Seyal (website in progress)',
  description: 'The Seyal website is being rebuilt. This page is a placeholder.',
  robots: { index: false, follow: false },
};

export const viewport: Viewport = {
  colorScheme: 'dark light',
  themeColor: '#17181b',
};

export default function RootLayout({ children }: { children: ReactNode }) {
  return (
    <html lang="en" data-theme="dark">
      <body>
        <a className="skip" href="#main">
          Skip to content
        </a>
        <header className="bar">
          <span className="brand">Seyal</span>
        </header>
        <main id="main">{children}</main>
      </body>
    </html>
  );
}
