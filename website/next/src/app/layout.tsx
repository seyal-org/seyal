import type { Metadata, Viewport } from 'next';
import type { ReactNode } from 'react';
import { Footer } from '@/components/chrome/Footer';
import { PaletteProvider } from '@/components/chrome/PaletteProvider';
import { PrefsProvider } from '@/components/chrome/PrefsProvider';
import { TitleBar } from '@/components/chrome/TitleBar';
import { loadEnv } from '@/lib/env';
import { THEME_COLORS, PREFS_SCRIPT } from '@site/prefs-script.ts';
import './globals.css';

const env = loadEnv();

export const metadata: Metadata = {
  metadataBase: new URL(env.siteUrl),
  title: { default: 'Seyal (website in progress)', template: '%s | Seyal' },
  description: 'The Seyal website is being rebuilt. This page is a placeholder.',
  robots: { index: false, follow: false },
  // A <meta name="referrer"> works on hosts that cannot send the Referrer-Policy header.
  referrer: 'strict-origin-when-cross-origin',
};

export const viewport: Viewport = {
  colorScheme: 'dark light',
  themeColor: THEME_COLORS.dark,
};

export default function RootLayout({ children }: { children: ReactNode }) {
  return (
    // data-theme and data-motion are set by the head script before paint, so React must not
    // treat the difference from the server defaults as a mismatch.
    <html lang="en" data-theme="dark" data-motion="on" suppressHydrationWarning>
      <head>
        <script dangerouslySetInnerHTML={{ __html: PREFS_SCRIPT }} />
      </head>
      <body>
        <PrefsProvider>
          <PaletteProvider>
            <a className="skip" href="#main">
              Skip to content
            </a>
            <TitleBar />
            <main id="main" tabIndex={-1}>
              {children}
            </main>
            <Footer />
          </PaletteProvider>
        </PrefsProvider>
      </body>
    </html>
  );
}
