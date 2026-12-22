import type { Metadata } from 'next';
import { DownloadBody } from '@/components/info/DownloadBody';
import { DOWNLOAD_STATE, RELEASES } from '@site/releases.ts';

export const metadata: Metadata = {
  title: 'Download',
  description:
    'Seyal is a native terminal for Apple Silicon Macs. Check whether a public release exists, how to verify it, or how to build from source.',
};

export default function DownloadPage() {
  return <DownloadBody state={DOWNLOAD_STATE} releases={RELEASES.releases} />;
}
