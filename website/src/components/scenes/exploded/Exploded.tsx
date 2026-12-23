import Link from 'next/link';
import { loadEnv } from '@/lib/env';
import { appImage } from '@site/images.ts';
import { ExplodedPanel } from './ExplodedPanel';
import section from '../../home/Section.module.css';
import styles from './Exploded.module.css';

/**
 * "Close the window. Work keeps going." Plain words, claims limited to what the docs say:
 * terminal/session-state.md (what closing a window, closing a pane, quitting and restarting each do),
 * start/concepts.md ("What stays running") and docs/service.md (the service owns the shells and the saved layout).
 * Live handoff of running programs to a new service (docs/adr/0004-live-handoff.md) is not claimed: it has no
 * customer documentation and does not carry scrollback. The diagram is text and CSS; the 3D scene is an
 * enhancement (ExplodedPanel). It is a drawing, and says so.
 */
export function Exploded() {
  const image = appImage('activity-sidebar');
  const file = image.srcset.webp
    .split(', ')
    .map((s) => s.split(' '))
    .find(([, w]) => w === '1280w')?.[0];
  if (!file) throw new Error('activity-sidebar has no 1280 px WebP');
  const src = `${loadEnv().basePath}/${file}`;
  return (
    <section id="how" className={`${section.section} ${styles.how}`} aria-labelledby="how-title">
      <div className={styles.pinwrap} data-stage="">
        <div className={styles.pin}>
          <div className={styles.copy}>
            <h2 id="how-title">Close the window. Work keeps going.</h2>
            <p className={styles.lede}>
              Your shells run in a background service, not in the window. Close the window and they carry on.
            </p>
            <ol className={styles.steps}>
              <li>
                <h3>The window is a view.</h3>
              </li>
              <li>
                <h3>A service holds the work.</h3>
              </li>
              <li>
                <h3>Open it again. Same panes.</h3>
              </li>
            </ol>
          </div>
          <figure className={styles.fig}>
            <ExplodedPanel src={src}>
              <div className={styles.diagram}>
                <div className={`${styles.card} ${styles.cWindow}`}>
                  <b>The window</b>
                  <span>What you look at.</span>
                </div>
                <div className={`${styles.card} ${styles.cService}`}>
                  <b>The background service</b>
                  <span>Holds your shells and layout.</span>
                </div>
                <div className={`${styles.card} ${styles.cProgs}`}>
                  <b>Your programs</b>
                  <span>What runs in them.</span>
                  <ul aria-label="Examples of programs">
                    <li>build</li>
                    <li>tests</li>
                    <li>logs</li>
                  </ul>
                </div>
                <p className={styles.closed}>Close the window: the top layer goes, the other two stay.</p>
              </div>
            </ExplodedPanel>
          </figure>
        </div>
      </div>
      <div className={styles.facts}>
        <ul>
          <li>
            <strong>Close the window.</strong> Shells keep running. Seyal may ask first.
          </li>
          <li>
            <strong>Close a pane.</strong> <kbd>⌘⇧T</kbd> reopens it for 10 seconds.
          </li>
          <li>
            <strong>Restart the Mac.</strong> The layout comes back with fresh shells.
          </li>
        </ul>
        <p>
          <Link className={styles.link} href="/docs/terminal/session-state/" prefetch={false}>
            Close, quit and restart
          </Link>
        </p>
      </div>
    </section>
  );
}
