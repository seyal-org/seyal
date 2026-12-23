import Link from 'next/link';
import { CALLERS, REGISTRY_LABEL, SAMPLE_ACTIONS, SAMPLE_COMMAND } from '@site/actions-sample.ts';
import { ActionsPanel } from './ActionsPanel';
import styles from './Actions.module.css';

/**
 * "Everything is an action. Script anything." The words follow docs/adr/0002-agent-native-api.md (every feature is a
 * typed action in the runtime's registry; the palette, CLI, socket API and MCP are derived from it) and the docs
 * (start/concepts.md, reference/cli.md, reference/headless.md). The diagram is server-rendered text and CSS; the
 * animated canvas is an enhancement (ActionsPanel). Commands and names come from site/actions-sample.ts and a test
 * checks each against the docs.
 */
export function Actions() {
  return (
    <section id="actions" className={styles.section} aria-labelledby="actions-title">
      <div className={styles.pinwrap} data-stage="">
        <div className={styles.pin}>
          <ActionsPanel>
            <div className={styles.diagram}>
              <ul className={styles.callers} aria-label="Ways to call an action">
                {CALLERS.map((c) => (
                  <li key={c.id}>
                    <span className={styles.caller}>{c.label}</span>
                    <span className={styles.callerText}>{c.text}</span>
                  </li>
                ))}
              </ul>
              <div className={styles.registry}>{REGISTRY_LABEL}</div>
              <div className={styles.term}>
                <p className={styles.cmd}>
                  <span aria-hidden="true">$ </span>
                  {SAMPLE_COMMAND}
                </p>
                <ul aria-label="Sample output, shortened">
                  {SAMPLE_ACTIONS.map((a) => (
                    <li key={a}>{a}</li>
                  ))}
                </ul>
              </div>
            </div>
          </ActionsPanel>
          <div className={styles.copy}>
            <h2 id="actions-title">Everything is an action. Script anything.</h2>
            <p>
              Every feature is an action. The palette, the command line, the socket API and MCP call the same ones,
              so a script or an agent can do what you do by hand.
            </p>
            <p>
              <Link className={styles.link} href="/docs/reference/cli/" prefetch={false}>
                Read the CLI reference
              </Link>
            </p>
          </div>
        </div>
      </div>
    </section>
  );
}
