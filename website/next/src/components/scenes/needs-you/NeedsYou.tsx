import Link from 'next/link';
import { claim, claimChipLabel } from '@site/claims.ts';
import { BOARD_SAMPLE } from '@site/demos.ts';
import { parseBoard } from '@site/demos-schema.ts';
import { StatusBoard } from './StatusBoard';
import section from '../../home/Section.module.css';
import styles from './NeedsYou.module.css';

/**
 * "Know which one needs you." The copy and the board rows are server-rendered in their final state. The
 * Cmd+J hint carries the status chip of the claim behind it (site/claims.ts), so the page cannot say more than
 * the docs back up. The board is a fixture, labelled as a sample.
 */
export function NeedsYou() {
  const rows = parseBoard(BOARD_SAMPLE);
  const jump = claim('jump-to-blocked');
  return (
    <section id="needs-you" className={`${section.section} ${styles.layout}`} aria-labelledby="needs-title">
      <div className={styles.copy}>
        <h2 id="needs-title">Know which one needs you.</h2>
        <p>
          A build, a deploy, a log, a test, an agent: which one is waiting for you? Seyal outlines the one that needs
          input, and <kbd>⌘J</kbd> takes you there.
        </p>
        <p className={styles.aside}>Works with any command that runs in a terminal.</p>
      </div>
      <StatusBoard
        rows={rows}
        hint={
          <>
            <kbd>⌘J</kbd> next blocked{' '}
            <Link
              className={styles.chip}
              href={`/docs/${jump.source.replace(/\.md#.*$/, '')}/#check-the-bell`}
              prefetch={false}
            >
              {claimChipLabel(jump)}
            </Link>
          </>
        }
      />
    </section>
  );
}
