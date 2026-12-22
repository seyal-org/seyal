import type { Status } from '@site/feature-demos.ts';
import { STATUS_LABEL } from '@/lib/demo-engine';
import styles from './Features.module.css';

/** Small state chip used inside the sample previews (Working, Needs input ...). */
export function StatusDot({ st }: { st: Exclude<Status, ''> }) {
  return (
    <span className={styles.chip} data-st={st}>
      <i aria-hidden="true" />
      <b>{STATUS_LABEL[st]}</b>
    </span>
  );
}
