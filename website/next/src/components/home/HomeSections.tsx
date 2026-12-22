import { HOME_SECTIONS } from './sections';
import styles from './Section.module.css';

export function HomeSections() {
  return (
    <div className={styles.field}>
      {HOME_SECTIONS.map(({ id, Component }) => (
        <Component key={id} />
      ))}
    </div>
  );
}
