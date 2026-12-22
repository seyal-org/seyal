import type { FeatureStatus } from '@site/features.ts';
import type { Status } from '@site/feature-demos.ts';
import { STATUS_LABEL } from '@/lib/demo-engine';
import styles from './Features.module.css';

/**
 * Feature status chip: text plus a dot, never colour alone. Deliberately trivial: the integration pass
 * swaps it for the claims-based chip, so it takes only a status from `site/features.ts`.
 */
export function StatusChip({ status }: { status: FeatureStatus }) {
  return <span className={`${styles.status} ${styles[`status_${status}`]}`}>{status}</span>;
}

/** Small state chip used inside the sample previews (Working, Needs input ...). */
export function StatusDot({ st }: { st: Exclude<Status, ''> }) {
  return (
    <span className={styles.chip} data-st={st}>
      <i aria-hidden="true" />
      <b>{STATUS_LABEL[st]}</b>
    </span>
  );
}
