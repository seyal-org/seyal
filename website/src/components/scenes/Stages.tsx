import { AppPicture } from './AppPicture';
import { AsksDemo } from './stages/AsksDemo';
import { DoorsDemo } from './stages/DoorsDemo';
import { HandoverDemo } from './stages/HandoverDemo';
import section from '../home/Section.module.css';
import styles from './stages/Stage.module.css';

const SIZES = '(min-width: 1100px) 700px, 100vw';
const HALF = '(min-width: 1100px) 400px, 100vw';
const pic = (id: Parameters<typeof AppPicture>[0]['id'], alt: string, sizes = SIZES) => <AppPicture id={id} alt={alt} sizes={sizes} />;

/** "Agents hand off. You stay informed." Drag a task to the receiving agent. Captures of two stand-in agents. */
export function Handover() {
  return (
    <section id="handover" className={section.section} aria-labelledby="handover-title">
      <div className={`${styles.stage} ${styles.flip}`}>
        <div className={styles.copy}>
          <h2 id="handover-title">Agents hand off. You stay informed.</h2>
          <p>Seyal delivers the task when the receiver is ready, then reports back.</p>
        </div>
        <HandoverDemo
          frames={[
            pic('handover-idle', 'Two agents, implement and review, side by side. Both are idle.'),
            pic('handover-working', 'The review agent is working. The implement agent is idle.'),
            pic('handover-done', 'The implement agent shows Done. The review agent is idle.'),
          ]}
        />
      </div>
    </section>
  );
}

/** "It asks. You decide, once." Press Y or N. One approval covers one call. */
export function Asks() {
  return (
    <section id="asks" className={section.section} aria-labelledby="asks-title">
      <div className={styles.stage}>
        <div className={styles.copy}>
          <h2 id="asks-title">It asks. You decide, once.</h2>
          <p>An approval covers one action, with those parameters, one time.</p>
          <p className={styles.fine}>Seyal doesn&rsquo;t sandbox programs. They run as you.</p>
        </div>
        <AsksDemo
          ask={pic('approval-ask', 'An approval request in Seyal naming the action and its exact parameters.')}
          allowed={pic('approval-allowed', 'The Seyal window after the request was allowed: the dialog is gone.')}
        />
      </div>
    </section>
  );
}

/** "Every button is an action." Four ways in, one action. */
export function Doors() {
  return (
    <section id="doors" className={section.section} aria-labelledby="doors-title">
      <div className={`${styles.stage} ${styles.flip} ${styles.wide}`}>
        <div className={styles.copy}>
          <h2 id="doors-title">Every button is an action.</h2>
          <p>The palette, command line, socket and MCP call the same registry.</p>
        </div>
        <DoorsDemo
          palette={pic('palette-pane', 'The Seyal command palette filtered to split, with Split Pane highlighted.', HALF)}
          result={pic('split-right', 'The Seyal window after the split: one tab, two panes side by side.', HALF)}
        />
      </div>
    </section>
  );
}
