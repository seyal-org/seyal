import { ClaimChip } from '@/components/ClaimChip';
import { BOARD_SAMPLE } from '@site/demos.ts';
import { parseBoard } from '@site/demos-schema.ts';
import { StatusBoard } from './StatusBoard';
import section from '../../home/Section.module.css';
import styles from './NeedsYou.module.css';

/**
 * "Know which one needs you." What the copy says is what the docs back (terminal/layout.md, agents.md,
 * terminal/notifications.md): Agents & processes lists running programs; a status in words exists for agents
 * Seyal can tell the state of, from the terminal (observed) or from the agent or a hook (claimed); Cmd+J goes to
 * the next blocked agent. It never says that a build, a test or a log gets a status. The board is a labelled
 * sample (site/demos.ts); the Cmd+J hint carries the chip of its claim.
 */
export function NeedsYou() {
  const rows = parseBoard(BOARD_SAMPLE);
  return (
    <section id="needs-you" className={`${section.section} ${styles.layout}`} aria-labelledby="needs-title">
      <div className={styles.copy}>
        <h2 id="needs-title">Know which one needs you.</h2>
        <p>
          Builds, deploys, logs, tests and agents are listed in one place. When Seyal can tell what an agent is doing, its
          row says so in words, and <kbd>⌘J</kbd> jumps to the next agent that is blocked.
        </p>
        <p className={styles.aside}>
          A status is observed on the terminal or reported by the agent or a hook, and the row says which. Other programs
          show as running. A foreground program is listed after 2 seconds, and <code>activity.ignore</code> hides
          programs by name. A status is a cue: open the pane before you trust it.
        </p>
      </div>
      <StatusBoard
        rows={rows}
        hint={
          <>
            <kbd>⌘J</kbd> next blocked agent <ClaimChip id="feature-attention" surface="home" />
          </>
        }
      />
    </section>
  );
}
