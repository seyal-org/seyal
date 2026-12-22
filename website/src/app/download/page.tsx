import type { Metadata } from 'next';
import { JsonLd } from '@/components/JsonLd';
import { metaFor } from '@/lib/seo';
import { softwareApplication } from '@site/jsonld.ts';
import { DownloadBody } from '@/components/info/DownloadBody';
import { DOWNLOAD_STATE, RELEASES } from '@site/releases.ts';

export function generateMetadata(): Metadata {
  return metaFor('/download/');
}

export default function DownloadPage() {
  return (
    <>
      <JsonLd nodes={(u) => [softwareApplication(u, RELEASES.releases)]} />
      <DownloadBody state={DOWNLOAD_STATE} releases={RELEASES.releases} />
    </>
  );
}
