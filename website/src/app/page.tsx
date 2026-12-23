import type { Metadata } from 'next';
import { HomeSections } from '@/components/home/HomeSections';
import { JsonLd } from '@/components/JsonLd';
import { Hero } from '@/components/scenes/Hero';
import { loadEnv } from '@/lib/env';
import { metaFor } from '@/lib/seo';
import { softwareApplication } from '@site/jsonld.ts';
import { RELEASES } from '@site/releases.ts';

export function generateMetadata(): Metadata {
  // Search engine verification tags are emitted on the home page only, and only when the deploy sets the variables.
  const { google, bing } = loadEnv().verification;
  return {
    ...metaFor('/'),
    ...(google || bing ? { verification: { ...(google ? { google } : {}), ...(bing ? { other: { 'msvalidate.01': bing } } : {}) } } : {}),
  };
}

export default function Home() {
  return (
    <>
      <JsonLd nodes={(u) => [softwareApplication(u, RELEASES.releases)]} />
      <Hero />
      <HomeSections />
    </>
  );
}
