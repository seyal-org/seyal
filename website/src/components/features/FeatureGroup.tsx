import { FEATURES, type Feature } from '@site/features.ts';
import type { FeatureGroup as Group } from '@site/feature-groups.ts';
import { AppPicture } from '@/components/scenes/AppPicture';
import { AsksVisual, HandoverVisual } from '@/components/scenes/Stages';
import { imageIdForScreen } from '@site/images.ts';
import { FeatureRow } from './FeatureRow';
import section from '../home/Section.module.css';
import styles from './Features.module.css';

const BY_ID = new Map(FEATURES.map((f) => [f.id, f]));

function visualFor(group: Group, members: readonly Feature[]) {
  if (group.visual === 'handover') return <HandoverVisual />;
  if (group.visual === 'asks') return <AsksVisual />;
  if (group.visual === 'shot') {
    const shot = members.flatMap((m) => m.shots ?? [])[0];
    if (!shot) return null;
    return (
      <figure className={styles.visual}>
        <AppPicture id={imageIdForScreen(shot.file)} alt={shot.alt} sizes="(min-width: 1100px) 640px, 100vw" />
      </figure>
    );
  }
  return null;
}

/** One group of /features/: a heading and one line, one visual, then its features as rows. */
export function FeatureGroup({ group }: { group: Group }) {
  const members = group.features.map((id) => {
    const f = BY_ID.get(id);
    if (!f) throw new Error(`feature group ${group.id}: unknown feature ${id}`);
    return f;
  });
  const visual = visualFor(group, members);
  return (
    <section id={group.id} className={section.section} aria-labelledby={`${group.id}-title`}>
      <div className={styles.group}>
        <div className={styles.gcopy}>
          <h2 id={`${group.id}-title`}>{group.title}</h2>
          <p>{group.lead}</p>
        </div>
        {visual ? <div className={styles.gvisual}>{visual}</div> : null}
        <div className={styles.rows}>
          {members.map((f) => (
            <FeatureRow key={f.id} feature={f} />
          ))}
        </div>
      </div>
    </section>
  );
}
