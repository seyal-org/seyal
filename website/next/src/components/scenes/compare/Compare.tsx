import { PLAIN_TERMINAL } from '@site/demos.ts';
import { appImage, captionFor } from '@site/images.ts';
import { AppPicture } from '../AppPicture';
import { CompareSlider } from './CompareSlider';
import styles from './Compare.module.css';
import section from '../../home/Section.module.css';

const SHOT = 'activity-sidebar' as const;

/**
 * "Same work. Different terminal." Both panes are plain server-rendered content: the "before" is a generic
 * single-pane terminal drawn in HTML, the "after" is the real capture. The slider only changes how much of
 * each one is visible.
 */
export function Compare() {
  const image = appImage(SHOT);
  return (
    <section id="compare" className={section.section} aria-labelledby="compare-title">
      <header className={section.head}>
        <h2 id="compare-title">Same work. Different terminal.</h2>
        <p>Persistent sessions, tabs and panes, and a status that shows which one needs you.</p>
      </header>
      <CompareSlider
        before={
          <div role="group" aria-label="Before: a plain single-pane terminal" className={styles.plain}>
            <pre>
              {PLAIN_TERMINAL.map((l, i) => (
                <span key={i} className={[styles[l.t], l.extra ? styles.extra : ''].filter(Boolean).join(' ')}>
                  {l.t === 'prompt' ? <span className={styles.pt}>$ </span> : null}
                  {l.text}
                  {'\n'}
                </span>
              ))}
              <span className={styles.pt}>$ </span>
              <span className={styles.cur} aria-hidden="true" />
            </pre>
            <span className={styles.tagB}>Before</span>
          </div>
        }
        after={
          <div className={styles.shot}>
            <AppPicture
              id={SHOT}
              alt="Seyal on macOS. The sidebar lists four tabs: Home, then deploy marked Needs input, editor marked Working and tests marked Succeeded. Its Agents and processes list and the Activity panel on the right show the same three with their states."
              sizes="(min-width: 1280px) 1240px, (min-width: 701px) 94vw, 100vw"
              className={styles.img}
            />
            <span className={styles.tagA}>After, in Seyal</span>
          </div>
        }
      />
      <p className={section.note}>
        Before is a generic plain terminal, drawn here. After is a capture of Seyal, resized and otherwise unchanged.{' '}
        {captionFor(image)} Drag the divider, or focus it and use the arrow keys.
      </p>
    </section>
  );
}
