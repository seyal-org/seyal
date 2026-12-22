import type { Metadata } from 'next';
import { ChangelogBody } from '@/components/info/ChangelogBody';
import { RELEASES } from '@site/releases.ts';

export const metadata: Metadata = {
  title: 'Changelog',
  description: 'Seyal release tags and their states, generated at build time, with the planned work that has no release yet.',
};

export default function ChangelogPage() {
  return <ChangelogBody releases={RELEASES.releases} />;
}
