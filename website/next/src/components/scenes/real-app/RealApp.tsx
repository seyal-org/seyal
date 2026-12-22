import { appImage, captionFor } from '@site/images.ts';
import { AppPicture } from '../AppPicture';
import { Parallax } from './Parallax';
import section from '../../home/Section.module.css';
import styles from './RealApp.module.css';

const SHOTS = [
  {
    id: 'tabs-agent',
    depth: 18,
    sizes: '(min-width: 1300px) 1240px, 100vw',
    alt: 'The Seyal window. The sidebar lists two tabs and a process, builder, marked Needs input. The terminal pane has an amber outline and prints Darwin arm64.',
    note: 'A pane marked Needs input is drawn with an amber outline.',
  },
  {
    id: 'light-theme',
    depth: 44,
    sizes: '(min-width: 900px) 640px, 100vw',
    alt: 'The Seyal window in the light theme. The sidebar lists one tab, Home. The terminal pane shows a selected line, Light theme on this Mac, and a shell prompt.',
    note: 'The same window in the light theme.',
  },
] as const;

/** "The real app": captures that are only resized, each with the commit that added it to the repository. Parallax is CSS-only depth. */
export function RealApp() {
  return (
    <section id="real-app" className={section.section} aria-labelledby="real-app-title">
      <header className={section.head}>
        <h2 id="real-app-title">The real app.</h2>
        <p>Captures of Seyal on macOS, resized and otherwise unchanged.</p>
      </header>
      <Parallax className={styles.grid}>
        {SHOTS.map((s) => (
          <div key={s.id} className={styles.slot} data-primary={s.id === SHOTS[0].id ? '' : undefined}>
            <figure className={styles.fig} data-depth={s.depth}>
              <div className={styles.frame}>
                <AppPicture id={s.id} alt={s.alt} sizes={s.sizes} className={styles.img} />
              </div>
              <figcaption>
                {s.note} {captionFor(appImage(s.id))}
              </figcaption>
            </figure>
          </div>
        ))}
      </Parallax>
    </section>
  );
}
