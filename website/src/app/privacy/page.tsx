import type { Metadata } from 'next';
import Link from 'next/link';
import { JsonLd } from '@/components/JsonLd';
import { metaFor } from '@/lib/seo';
import { loadAnalytics } from '@/lib/analytics';
import { PRIVACY_LAST_UPDATED, privacyModel } from '@site/analytics/privacy.ts';
import { REPO_URL } from '@site/nav.ts';
import { CountToggle } from './CountToggle';
import styles from './page.module.css';

export function generateMetadata(): Metadata {
  const counting = privacyModel(loadAnalytics()).state === 'on';
  return metaFor('/privacy/', {
    description: counting
      ? 'What the Seyal app and this website collect: the app collects nothing; the website counts visits without cookies.'
      : 'What the Seyal app and this website collect: the app collects nothing, and this website does not count visits.',
  });
}

const ISSUES_URL = `${REPO_URL}/issues`;
const SECURITY_POLICY_URL = `${REPO_URL}/security/policy`;
const APP_PRIVACY_URL = `${REPO_URL}/blob/main/docs/security.md`;

export default function PrivacyPage() {
  const model = privacyModel(loadAnalytics());
  const { provider } = model;
  return (
    <article className={styles.page}>
      <JsonLd />
      <h1>Privacy</h1>
      <p className={styles.lede}>
        The Seyal app collects nothing. This page is about the app and, separately, about this website.
      </p>

      <section aria-labelledby="app">
        <h2 id="app">The Seyal app</h2>
        <p>
          <strong>The Seyal app collects no telemetry or analytics.</strong> It sends no usage numbers, no crash
          reports and no identifiers anywhere. Bug reports use local diagnostics that stay on your machine until you
          share them. {model.state === 'off' ? 'This website counts nothing either (see below). ' : 'This is independent of the website analytics described below. '}See{' '}
          <Link prefetch={false} href="/docs/help/support/">Support and diagnostics</Link> and the{' '}
          <a href={APP_PRIVACY_URL}>security and data reference</a>.
        </p>
      </section>

      <section aria-labelledby="site">
        <h2 id="site">This website</h2>
        <p>
          <strong>{model.headline}</strong>
        </p>
        {model.state === 'off' && (
          <p>
            Nothing on this site is counted, and no request leaves your browser for analytics. If counting is switched
            on later, this page changes first and lists what is sent. Everything below describes what the site&apos;s
            code can send when it is switched on.
          </p>
        )}
        {model.state === 'on' && provider && (
          <p>
            Visits are counted by <a href={provider.policyUrl}>{provider.name}</a>, processed and stored in the{' '}
            {provider.region}. Our own code sends each event from your browser to <code>{model.endpointHost}</code>;
            no script from the provider is loaded.
          </p>
        )}
        {model.state === 'test' && <p>Nothing is sent over the network by this build.</p>}
      </section>

      <section aria-labelledby="counted">
        <h2 id="counted">What is counted</h2>
        <p>
          Each event carries the page address without any query string or fragment, the address you came from reduced
          to its site name (only on the first page of a visit) and the properties listed here. The provider adds the time it received the event. Nothing else.
        </p>
        <div className={styles.scroll}>
          <table className={styles.table}>
            <thead>
              <tr>
                <th scope="col">Event</th>
                <th scope="col">What it means</th>
                <th scope="col">Where</th>
                <th scope="col">Properties</th>
              </tr>
            </thead>
            <tbody>
              {model.events.map((e) => (
                <tr key={e.name}>
                  <th scope="row">
                    <code>{e.name}</code>
                  </th>
                  <td data-label="What it means">{e.collects}</td>
                  <td data-label="Where">{e.firedBy}</td>
                  <td data-label="Properties">
                    {e.props.length === 0 ? (
                      'None'
                    ) : (
                      <ul className={styles.props}>
                        {e.props.map((p) => (
                          <li key={p}>{p}</li>
                        ))}
                      </ul>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>

      <section aria-labelledby="not">
        <h2 id="not">What is not collected</h2>
        <ul>
          <li>No cookies, and no identifiers in local storage. The only values this site keeps in your browser are your own choices, listed below. They stay on your device and are never sent.</li>
          <li>No fingerprinting, no advertising and no tracking across other sites. {model.state === 'off' ? 'This site sends no events to anybody.' : 'Events go only to the provider named on this page, and to nobody else from this site.'}</li>
          <li>No text you type. {model.state === 'off' ? 'The words in the search box are never read.' : 'Opening search is counted; the words are never read.'}</li>
          <li>No query strings or fragments from addresses, no names, no email addresses, no account data.</li>
          <li>
            {model.state === 'on'
              ? 'Any web request necessarily shows your IP address and User-Agent to the server that receives it, and that includes the provider’s server when counting is on. Our code never reads or stores them; the provider handles them as described below.'
              : 'Any web request necessarily shows your IP address and User-Agent to the server that serves this site. Our code never reads or stores them.'}
          </li>
        </ul>
        <h3 className={styles.h3}>Kept in your browser</h3>
        <ul>
          {model.storedKeys.map((k) => (
            <li key={k.key}>
              <code>{k.key}</code>: {k.holds}
            </li>
          ))}
        </ul>
      </section>

      <section aria-labelledby="choices">
        <h2 id="choices">Your choices</h2>
        <p>
          If your browser sends the Global Privacy Control signal or Do Not Track, this site sends nothing; the check
          runs before every event.{model.canOptOut ? ' The switch below does the same for this browser, and a content blocker also works.' : ' A content blocker also works.'}
          Nothing is stored on your device for tracking, so no banner is shown. This page describes what the site does;
          it is not a legal opinion.
        </p>
        {model.canOptOut ? (
          <div>
            <CountToggle />
          </div>
        ) : (
          <p>This site is not counting, so there is nothing to switch off.</p>
        )}
      </section>

      {provider && (
        <section aria-labelledby="provider">
          <h2 id="provider">The provider</h2>
          <p>
            What follows is from the provider&apos;s own <a href={provider.policyUrl}>data policy</a>, read on{' '}
            {PRIVACY_LAST_UPDATED}; the provider can change it.
          </p>
          <ul>
            {provider.handling.map((t) => (
              <li key={t}>{t}</li>
            ))}
          </ul>
          <p>Retention:</p>
          <ul>
            {provider.retention.map((t) => (
              <li key={t}>{t}</li>
            ))}
          </ul>
        </section>
      )}

      <section aria-labelledby="contact">
        <h2 id="contact">Questions</h2>
        <p>
          Ask in the project&apos;s <a href={ISSUES_URL}>issue tracker</a>. For a security concern use the{' '}
          <a href={SECURITY_POLICY_URL}>security policy</a>.
        </p>
        <p className={styles.updated}>
          Last updated <time dateTime={PRIVACY_LAST_UPDATED}>{PRIVACY_LAST_UPDATED}</time>.
        </p>
      </section>
    </article>
  );
}
