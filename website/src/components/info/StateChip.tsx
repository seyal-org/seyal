import styles from './info.module.css';

// The release state of a tag (Draft, Withdrawn, Beta, Stable ...): a fact about a tag, not a feature status. Feature
// statuses (Development build, Experimental, Planned, Shipped) are only ever rendered by components/ClaimChip.tsx.
// Dot plus words, never colour alone.
export type ChipTone = 'neutral' | 'bad' | 'preview' | 'ok';

export function StateChip({ tone, children }: { tone: ChipTone; children: string }) {
  return <span className={[styles.chip, styles[`tone_${tone}`]].filter(Boolean).join(' ')}>{children}</span>;
}
