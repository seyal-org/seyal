import { MILESTONES } from '@site/milestones.ts';
import { sourceUrl } from '@site/sources.ts';
import type { Release, ReleaseState } from '@site/releases-schema.ts';
import Link from 'next/link';
import { Page } from './Page';
import { PageHead } from './PageHead';
import { Sources } from './Sources';
import { ClaimChip } from '@/components/ClaimChip';
import { StateChip, type ChipTone } from './StateChip';
import styles from './info.module.css';

const CHIP: Record<ReleaseState, { tone: ChipTone; label: string; text: string }> = {
  'tag-only': { tone: 'neutral', label: 'Tag only', text: 'A Git tag with no public GitHub release.' },
  draft: {
    tone: 'neutral',
    label: 'Contributor draft',
    text: 'A draft GitHub release, visible to contributors only. Its notes are not public.',
  },
  withdrawn: {
    tone: 'bad',
    label: 'Withdrawn',
    text: 'The download was withdrawn. Release status records the evidence against this tag.',
  },
  beta: { tone: 'preview', label: 'Beta', text: 'A public beta release.' },
  stable: { tone: 'ok', label: 'Stable', text: 'A public stable release.' },
};

export function ChangelogBody({ releases }: { releases: readonly Release[] }) {
  return (
    <Page>
      <PageHead title="Changelog." sub="Tags and their states.">
        Generated at build time from Git tags and public release notes. Drafts and withdrawn tags show their state only.
        Nothing in a draft or withdrawn entry is installable.
      </PageHead>

      <section aria-labelledby="releases-h">
        <h2 id="releases-h" className={styles.sectionHead}>
          Releases
        </h2>
        {releases.length === 0 ? (
          <div className={`${styles.card} ${styles.panel}`}>
            <h3 className={styles.h3}>No releases yet.</h3>
            <p>No release tags were found in this build. Follow the repository for the first one.</p>
          </div>
        ) : (
          <ol className={styles.list}>
            {releases.map((r) => {
              const c = CHIP[r.state];
              return (
                <li key={r.tag} className={`${styles.card} ${styles.cl}`}>
                  <div>
                    <span className={styles.note}>Commit date</span>
                    <br />
                    <time dateTime={r.date}>{r.date}</time>
                    <br />
                    <code>{r.commit}</code>
                  </div>
                  <div>
                    <h3 className={styles.clh}>
                      {r.tag} <StateChip tone={c.tone}>{c.label}</StateChip>
                    </h3>
                    <p className={styles.note}>
                      {c.text}
                      {r.state === 'withdrawn' && (
                        <>
                          {' '}
                          See <Link prefetch={false} href="/docs/help/release-status/">Release status</Link>.
                        </>
                      )}
                    </p>
                    {r.notes && (
                      <ul>
                        {r.notes.map((n) => (
                          <li key={n}>{n}</li>
                        ))}
                      </ul>
                    )}
                  </div>
                </li>
              );
            })}
          </ol>
        )}
      </section>

      <section aria-labelledby="next-h">
        <h2 id="next-h" className={styles.sectionHead}>
          Planned
        </h2>
        <ul className={styles.list}>
          {MILESTONES.map((m) => (
            <li key={m.id} className={`${styles.card} ${styles.cl}`}>
              <div>
                <span className={styles.note}>not scheduled</span>
              </div>
              <div>
                <h3 className={styles.clh}>
                  {m.title} <ClaimChip id={m.claim} surface="changelog" />
                </h3>
                <p className={styles.note}>
                  {m.body} {m.link && <a href={m.link.href}>{m.link.label}</a>}
                </p>
                <Sources paths={[m.source]} />
              </div>
            </li>
          ))}
        </ul>
        <p className={styles.after}>
          Behaviour changes for existing users are in the{' '}
          <a href={sourceUrl('docs/upgrade.md')}>upgrade notes</a>. A feed is not published yet.
        </p>
      </section>
    </Page>
  );
}
