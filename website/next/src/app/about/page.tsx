import type { Metadata } from 'next';
import { Inline } from '@/components/info/Inline';
import { Page } from '@/components/info/Page';
import { PageHead } from '@/components/info/PageHead';
import { Sources } from '@/components/info/Sources';
import styles from '@/components/info/info.module.css';
import { ABOUT_SOURCES, BUILT_WITH, NAME_ORIGIN, PRINCIPLES, PRINCIPLES_SOURCE } from '@site/about.ts';
import { LICENSE_URL, REPO_URL } from '@site/nav.ts';
import { sourceUrl } from '@site/sources.ts';

export const metadata: Metadata = {
  title: 'About',
  description: 'Seyal is open source under the Apache License 2.0, written in Rust. How it is built, where its name comes from, how to contribute.',
};

export default function AboutPage() {
  return (
    <Page>
      <PageHead title="About." sub="Open source, in Rust.">
        Seyal is released under the <a href={LICENSE_URL}>Apache License 2.0</a>. The repository is{' '}
        <a href={REPO_URL}>github.com/seyal-org/seyal</a>.
      </PageHead>
      <div className={styles.three}>
        {BUILT_WITH.map((b) => (
          <section key={b.title} className={`${styles.card} ${styles.mini}`}>
            <h2 className={styles.h3}>{b.title}</h2>
            <p>
              <Inline text={b.body} />
            </p>
            <Sources paths={b.sources} />
          </section>
        ))}
      </div>
      <section className={`${styles.card} ${styles.panel}`} aria-labelledby="name-h">
        <h2 id="name-h" className={styles.h3}>
          The name
        </h2>
        <p>
          Seyal is Tamil for {NAME_ORIGIN.meaning} (<span lang="ta">{NAME_ORIGIN.tamil}</span>). {NAME_ORIGIN.reading}
        </p>
      </section>
      <section className={`${styles.card} ${styles.panel}`} aria-labelledby="principles-h">
        <h2 id="principles-h" className={styles.h3}>
          What it is for
        </h2>
        <ul className={styles.principles}>
          {PRINCIPLES.map((p) => (
            <li key={p.title}>
              <strong>{p.title}.</strong> {p.body}
            </li>
          ))}
        </ul>
        <Sources paths={[PRINCIPLES_SOURCE]} />
      </section>
      <section className={`${styles.card} ${styles.panel}`} aria-labelledby="contrib-h">
        <h2 id="contrib-h" className={styles.h3}>
          Contributing
        </h2>
        <p>
          Project rules are in <a href={sourceUrl('AGENTS.md')}>AGENTS.md</a> and the checks every change must pass are in{' '}
          <a href={sourceUrl('docs/engineering.md')}>docs/engineering.md</a>. The README lists the build and check commands (<a href={sourceUrl('README.md')}>README.md</a>).
        </p>
        <Sources paths={ABOUT_SOURCES} />
      </section>
    </Page>
  );
}
