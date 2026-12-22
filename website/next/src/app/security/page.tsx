import type { Metadata } from 'next';
import { Inline } from '@/components/info/Inline';
import { Page } from '@/components/info/Page';
import { PageHead } from '@/components/info/PageHead';
import { Sources } from '@/components/info/Sources';
import { StateChip } from '@/components/info/StateChip';
import styles from '@/components/info/info.module.css';
import { REPO_URL } from '@site/nav.ts';
import { DISCLOSURE, SECURITY_POINTS } from '@site/security-points.ts';
import { sourceUrl } from '@site/sources.ts';

export const metadata: Metadata = {
  title: 'Security and privacy',
  description:
    'What Seyal protects, what it does not, and how to report a vulnerability. Every point links to the document it comes from.',
};

export default function SecurityPage() {
  return (
    <Page>
      <PageHead title="Security and privacy." sub="Twelve points, each with its source.">
        Seyal runs programs with your privileges. This page states what it protects and what it does not.
      </PageHead>
      <div className={`${styles.card} ${styles.panel}`}>
        <ol className={styles.points}>
          {SECURITY_POINTS.map((p) => (
            <li key={p.id} id={p.id}>
              <strong>{p.title}</strong> <Inline text={p.body} />{' '}
              {p.preview && <StateChip tone="preview">Preview</StateChip>}
              <Sources paths={p.sources} />
            </li>
          ))}
        </ol>
      </div>
      <section className={`${styles.card} ${styles.panel}`} id="report" aria-labelledby="report-h">
        <h2 id="report-h" className={styles.h3}>
          Report a vulnerability
        </h2>
        {DISCLOSURE.lines.map((l) => (
          <p key={l}>{l}</p>
        ))}
        <div className={styles.btns}>
          <a className={`${styles.btn} ${styles.pri}`} href={DISCLOSURE.reportUrl}>
            Report privately
          </a>
          <a className={styles.btn} href={`${REPO_URL}/security/policy`}>
            Repository security policy
          </a>
        </div>
        <Sources paths={[DISCLOSURE.policyPath]} />
        <p className={styles.note}>
          The policy lives in <a href={sourceUrl(DISCLOSURE.policyPath)}>SECURITY.md</a>. This page lists no audit,
          certification or compliance claim because none is recorded in the repository.
        </p>
      </section>
    </Page>
  );
}
