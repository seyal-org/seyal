import styles from './info.module.css';

// A small local chip: dot plus words, never colour alone. It takes a typed tone and a label from the
// page's own data; claim chips with the status vocabulary belong to the claims registry (another slice).
export type ChipTone = 'neutral' | 'bad' | 'preview' | 'planned' | 'ok';

export function StateChip({ tone, children }: { tone: ChipTone; children: string }) {
  return <span className={`${styles.chip} ${styles[`tone_${tone}`]}`}>{children}</span>;
}
