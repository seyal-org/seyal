import type { Metadata } from 'next';
import { JsonLd } from '@/components/JsonLd';
import { metaFor } from '@/lib/seo';
import { faqPage } from '@site/jsonld.ts';
import { Inline } from '@/components/info/Inline';
import { Page } from '@/components/info/Page';
import { PageHead } from '@/components/info/PageHead';
import { Sources } from '@/components/info/Sources';
import styles from '@/components/info/info.module.css';
import { FAQ, answerFor } from '@site/faq.ts';
import { DOWNLOAD_STATE } from '@site/releases.ts';

export function generateMetadata(): Metadata {
  return metaFor('/faq/');
}

export default function FaqPage() {
  return (
    <Page>
      <JsonLd nodes={(u) => [faqPage(u, FAQ.map((f) => ({ question: f.question, answer: answerFor(f, DOWNLOAD_STATE) })))]} />
      <PageHead title="Questions." sub="Answered from the docs.">
        Each answer names its source. Live agent sessions and real remote machines are not verified yet; the answers say so where
        it matters.
      </PageHead>
      <div className={`${styles.card} ${styles.panel}`}>
        {FAQ.map((item) => (
          <section key={item.id} id={item.id} className={styles.qa} aria-labelledby={`${item.id}-q`}>
            <h2 id={`${item.id}-q`} className={styles.h3}>
              {item.question}
            </h2>
            <p>
              <Inline text={answerFor(item, DOWNLOAD_STATE)} />
            </p>
            <Sources paths={item.sources} />
          </section>
        ))}
      </div>
    </Page>
  );
}
