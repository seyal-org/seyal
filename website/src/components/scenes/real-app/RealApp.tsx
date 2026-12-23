import { AppPicture } from '../AppPicture';
import { Parallax } from './Parallax';
import section from '../../home/Section.module.css';
import styles from './RealApp.module.css';

const SHOT = {
  id: 'tabs-agent',
  sizes: '(min-width: 1300px) 1240px, 100vw',
  alt: 'The Seyal window. The sidebar lists two tabs and a process, builder, marked Needs input. The terminal pane has an amber outline and prints Darwin arm64.',
} as const;

/** "The real app": one capture, only resized. */
export function RealApp() {
  return (
    <section id="real-app" className={section.section} aria-labelledby="real-app-title">
      <header className={section.head}>
        <h2 id="real-app-title">A pane that needs you gets an amber outline.</h2>
      </header>
      <Parallax className={styles.grid}>
        <div className={styles.slot} data-primary="">
          <figure className={styles.fig} data-depth={18}>
            <div className={styles.frame}>
              <AppPicture id={SHOT.id} alt={SHOT.alt} sizes={SHOT.sizes} className={styles.img} />
            </div>
          </figure>
        </div>
      </Parallax>
    </section>
  );
}
