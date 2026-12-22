import type { Metadata } from 'next';
import { HomeSections } from '@/components/home/HomeSections';
import { JsonLd } from '@/components/JsonLd';
import { Hero } from '@/components/scenes/Hero';
import { metaFor } from '@/lib/seo';
import { softwareApplication } from '@site/jsonld.ts';
import { RELEASES } from '@site/releases.ts';

export function generateMetadata(): Metadata {
  return metaFor('/');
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
