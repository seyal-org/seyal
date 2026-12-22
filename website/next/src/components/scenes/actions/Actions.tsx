import Link from 'next/link';
import { CALLERS, DESKTOP_COMMAND, REGISTRY_LABEL, SAMPLE_ACTIONS, SAMPLE_COMMAND } from '@site/actions-sample.ts';
import { ActionsPanel } from './ActionsPanel';
import section from '../../home/Section.module.css';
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
    <section id="actions" className={section.section} aria-labelledby="actions-title">
      <div className={styles.pinwrap} data-stage="">
        <div className={styles.pin}>
          <div className={styles.copy}>
            <h2 id="actions-title">Everything is an action. Script anything.</h2>
            <p>
              Every feature is a named action in Seyal&rsquo;s runtime. That is a design rule, not a promise about each
              build. The action palette, the command line, the socket API and MCP all expose the runtime&rsquo;s
              actions, so a script or an agent can reach what you reach by hand.
            </p>
            <p className={styles.aside}>
              Some actions need a window, such as taking a screenshot; listing sessions works from a headless runtime.
              In the desktop app run <code>{DESKTOP_COMMAND}</code>; with the headless runtime run{' '}
              <code>{SAMPLE_COMMAND}</code> to see every action your build has, with its parameters and permissions.
            </p>
            <p>
              <Link className={styles.link} href="/docs/reference/cli/" prefetch={false}>
                Read the CLI reference
              </Link>
            </p>
          </div>
          <figure className={styles.fig}>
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
            <figcaption>
              Diagram: three ways in, one registry, one result. A sample, not a live session; the real list is longer.
            </figcaption>
          </figure>
        </div>
      </div>
    </section>
  );
}
