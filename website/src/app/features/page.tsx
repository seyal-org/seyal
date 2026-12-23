import type { Metadata } from 'next';
import { JsonLd } from '@/components/JsonLd';
import { metaFor } from '@/lib/seo';
import { ClaimChip } from '@/components/ClaimChip';
import { FeatureGroup } from '@/components/features/FeatureGroup';
import { OpenOnHash } from '@/components/features/OpenOnHash';
import { HeadingSweep } from '@/components/home/HeadingSweep';
import { SectionSweep } from '@/components/home/SectionSweep';
import { FEATURE_GROUPS } from '@site/feature-groups.ts';
import styles from '@/components/features/Features.module.css';

export function generateMetadata(): Metadata {
  return metaFor('/features/');
}

export default function FeaturesPage() {
  return (
    <div className={styles.page}>
      <JsonLd />
      <OpenOnHash />
      <HeadingSweep />
      <SectionSweep />
      <header className={styles.pagehead}>
        <h1>
          Features.<span>What it does, and how far each part is proven.</span>
        </h1>
        <p>Open a feature for its detail, a sample and the docs it comes from.</p>
        <div className={styles.legend}>
          <span>
            <ClaimChip id="feature-persistence" surface="features" /> development build only, not in a public release
          </span>
          <span>
            <ClaimChip id="feature-attention" surface="features" /> present, with stated limits
          </span>
        </div>
        <nav className={styles.toc} aria-label="Features">
          {FEATURE_GROUPS.map((g) => (
            <a key={g.id} href={`#${g.id}`}>
              {g.title.replace(/\.$/, '')}
            </a>
          ))}
        </nav>
      </header>
      {FEATURE_GROUPS.map((g) => (
        <FeatureGroup key={g.id} group={g} />
      ))}
    </div>
  );
}
