import Link from 'next/link';
import { loadEnv } from '@/lib/env';
import { appImage, captionFor } from '@site/images.ts';
import { ExplodedPanel } from './ExplodedPanel';
import section from '../../home/Section.module.css';
import styles from './Exploded.module.css';

/**
 * "Close the window. Your work keeps going." Plain words, claims limited to what the docs say:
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
            <h2 id="how-title">Close the window. Your work keeps going.</h2>
            <p className={styles.lede}>
              Your shells run in a background service, not in the window. Close the window and they carry on. Open
              Seyal again to get back to them.
            </p>
            <ol className={styles.steps}>
              <li>
                <h3>The window is a view.</h3>
                <p>
                  It shows your tabs and panes: a title bar, the list of what is running, the terminal and a side
                  panel. It is where you look, not where your programs run.
                </p>
              </li>
              <li>
                <h3>A background service holds the work.</h3>
                <p>
                  Your shells, and the programs running in them, belong to the service. It also saves your layout as it
                  changes.
                </p>
              </li>
              <li>
                <h3>Close the window. The work stays.</h3>
                <p>
                  The service keeps running with no window, and reopening Seyal puts you back in the same panes. On the
                  development branch closing may ask first; see below.
                </p>
              </li>
            </ol>
          </div>
          <figure className={styles.fig}>
            <ExplodedPanel src={src}>
              <div className={styles.diagram}>
                <div className={`${styles.card} ${styles.cWindow}`}>
                  <b>The window</b>
                  <span>Title bar, tabs, panes, side panel. What you look at.</span>
                </div>
                <div className={`${styles.card} ${styles.cService}`}>
                  <b>The background service</b>
                  <span>Holds your terminals and your layout. Keeps running with no window.</span>
                </div>
                <div className={`${styles.card} ${styles.cProgs}`}>
                  <b>Your programs</b>
                  <span>Shells, and what runs in them. Examples:</span>
                  <ul aria-label="Examples of programs">
                    <li>build</li>
                    <li>tests</li>
                    <li>logs</li>
                  </ul>
                </div>
                <p className={styles.closed}>Close the window: the top layer goes, the other two stay.</p>
              </div>
            </ExplodedPanel>
            <figcaption>
              A diagram, not a live view. The window parts are cut from a capture. {captionFor(image)}
            </figcaption>
          </figure>
        </div>
      </div>
      <div className={styles.facts}>
        <h3>What keeps running, and what does not</h3>
        <ul>
          <li>
            <strong>Close the window:</strong> the shells keep running in the background service. Reopen Seyal to
            return to them. On the development branch the default setting, <code>quit.behavior = &quot;ask&quot;</code>,
            asks when something is running: choose <em>Keep running in background and close</em>, or set it to{' '}
            <code>keep</code>.
          </li>
          <li>
            <strong>Close a pane:</strong> Seyal keeps its shell for a short time, 10 seconds by default
            (<code>mux.undo_close_secs</code>), so that Cmd+Shift+T can reopen it if its tab is unchanged. After that,
            or with the setting at 0, the shell ends.
          </li>
          <li>
            <strong>Stop the service</strong> (<em>Quit Seyal and End All Shells</em> in the palette&rsquo;s advanced
            commands): the service ends its shells and keeps the saved layout. On the development branch Cmd+Q does
            the same without asking when nothing is running.
          </li>
          <li>
            <strong>A window started with <code>--local</code>:</strong> it hosts its own runtime, so its shells end
            when it closes.
          </li>
          <li>
            <strong>Restart the service or the Mac:</strong> Seyal can restore the layout and working directories, with
            fresh shells. Start again any program you still need.
          </li>
        </ul>
        <p>
          <Link className={styles.link} href="/docs/terminal/session-state/" prefetch={false}>
            What happens when you close, quit or restart Seyal
          </Link>
        </p>
      </div>
    </section>
  );
}
