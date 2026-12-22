import type { Metadata } from 'next';
import { ClaimChip } from '@/components/ClaimChip';
import { FeatureSection } from '@/components/features/FeatureSection';
import { FEATURES } from '@site/features.ts';
import styles from '@/components/features/Features.module.css';

export const metadata: Metadata = {
  title: 'Features',
  description:
    'What Seyal does, with a status on every feature and a link to its docs. Previews are labelled samples. No public release yet.',
};

export default function FeaturesPage() {
  return (
    <div className={styles.page}>
      <header className={`${styles.card} ${styles.pagehead}`}>
        <h1>
          Features.<span>What it does, and how far each part is proven.</span>
        </h1>
        <p>
          One page, one anchor per feature. Every feature links to its docs, and carries the status the docs give it where they give one. Each preview is a
          labelled sample: it replays an abbreviated transcript when you press Replay.
        </p>
        <div className={styles.legend}>
          <span>
            <ClaimChip id="feature-persistence" surface="features" /> on the development build, not in a public release
          </span>
          <span>
            <ClaimChip id="feature-attention" surface="features" /> present, with stated limits
          </span>
        </div>
      </header>
      <nav className={`${styles.card} ${styles.toc}`} aria-label="Features">
        {FEATURES.map((f) => (
          <a key={f.id} href={`#${f.id}`}>
            {f.title.replace(/\.$/, '')}
          </a>
        ))}
      </nav>
      {FEATURES.map((f) => (
        <FeatureSection key={f.id} feature={f} />
      ))}
    </div>
  );
}
