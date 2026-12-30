import { AppPicture } from './AppPicture';
import { AsksDemo } from './stages/AsksDemo';
import { HandoverDemo } from './stages/HandoverDemo';
import section from '../home/Section.module.css';
import styles from './stages/Stage.module.css';

const SIZES = '(min-width: 1100px) 700px, 100vw';
const pic = (id: Parameters<typeof AppPicture>[0]['id'], alt: string, sizes = SIZES) => <AppPicture id={id} alt={alt} sizes={sizes} />;

/** The hand-off demo without its heading: home and /features/ both show it. */
export function HandoverVisual() {
  return (
    <HandoverDemo
      frames={[
        pic('handover-idle', 'Two agents, implement and review, side by side. Both are idle.'),
        pic('handover-working', 'The review agent is working. The implement agent is idle.'),
        pic('handover-done', 'The implement agent shows Done. The review agent is idle.'),
      ]}
    />
  );
}

/** The approval demo without its heading. */
export function AsksVisual() {
  return (
    <AsksDemo
      ask={pic('approval-ask', 'An approval request in Seyal naming the action and its exact parameters.')}
      allowed={pic('approval-allowed', 'The Seyal window after the request was allowed: the dialog is gone.')}
    />
  );
}

/** "Hand a task to another agent." Hand off a task to the receiving agent. Captures of two stand-in agents. */
export function Handover() {
  return (
    <section id="handover" className={section.section} aria-labelledby="handover-title">
      <div className={`${styles.stage} ${styles.flip}`}>
        <div className={styles.copy}>
          <h2 id="handover-title">Hand a task to another agent.</h2>
          <p>Hand off a task to an agent. Seyal waits until it is idle, delivers the task, and tells you when it is done.</p>
        </div>
        <HandoverVisual />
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
        <AsksVisual />
      </div>
    </section>
  );
}
