import type { Metadata } from 'next';
import { JsonLd } from '@/components/JsonLd';
import { metaFor } from '@/lib/seo';
import { ChangelogBody } from '@/components/info/ChangelogBody';
import { RELEASES } from '@site/releases.ts';

export function generateMetadata(): Metadata {
  return metaFor('/changelog/');
}

export default function ChangelogPage() {
  return (
    <>
      <JsonLd />
      <ChangelogBody releases={RELEASES.releases} />
    </>
  );
}
