import Link from 'next/link';
import { LANGS } from '@site/langs.ts';
import { parseLangs, RTL_SCRIPTS } from '@site/langs-schema.ts';
import { CellField } from './cellfield/CellField';
import styles from './Hero.module.css';

/**
 * Home hero. Everything a visitor, crawler or agent needs is plain server-rendered HTML: the h1, the
 * sentence under it, the buttons, the honest status line, the two caption lines and the list of names.
 * The terminal word is CSS text (`.staticWord`) until the WebGL layer has drawn its first frame.
 * The copy avoids unmeasured adjectives (see PRODUCTION-PLAN section 2: "fast" needs a measurement link).
 */
export function Hero() {
  const langs = parseLangs(LANGS);
  return (
    <>
      <section className={styles.hero} aria-labelledby="hero-title">
        <div className={styles.term}>
          <div className={styles.tbar} aria-hidden="true">
            <i className={styles.red} />
            <i className={styles.yellow} />
            <i className={styles.green} />
            <span className={styles.ttl} translate="no">
              seyal
            </span>
          </div>
          <div className={styles.tbody} data-layer="static" aria-hidden="true">
            <div className={styles.staticWord} data-prompt="$ seyal" data-word="Seyal" />
            <CellField />
          </div>
          <div className={styles.tfoot}>
            <span>
              <b>Seyal, in the scripts people write it</b> (name transliterations, not translations)
            </span>
            <span>
              Seyal is Tamil for action (
              <span lang="ta" className={styles.tamil}>
                செயல்
              </span>
              ). Less talk, more doing.
            </span>
          </div>
        </div>
        <div className={styles.copy}>
          <h1 id="hero-title">The terminal that keeps your work running.</h1>
          <p className={styles.lede}>
            Seyal is a native terminal for everyday command-line work. Shells, builds, logs and tools stay organised
            in one window, and keep running when you close it.
          </p>
          <p className={styles.actions}>
            <a className={styles.btn} href="#compare">
              See the difference
            </a>
            <Link className={styles.docs} href="/docs/">
              Read the docs
            </Link>
          </p>
          <p className={styles.fine}>Preview. macOS Apple Silicon. No public release yet.</p>
        </div>
        <details className={styles.names}>
          <summary>Seyal in {langs.length} languages</summary>
          <p>The name written in each language. These are transliterations of the name, not translations.</p>
          <ul>
            {langs.map((l) => (
              <li key={l.code} data-evt="language_hover" data-evt-script={l.code}>
                <span lang={l.lang} dir={RTL_SCRIPTS.has(l.script) ? 'rtl' : undefined} className={styles.nameText}>
                  {l.text}
                </span>{' '}
                <small>
                  {l.language}, {l.script} script
                  {l.origin ? ', an ordinary word meaning action and the source of the name' : ''}
                </small>
              </li>
            ))}
          </ul>
        </details>
      </section>
      <section id="compare" className={styles.next} aria-labelledby="compare-title">
        <h2 id="compare-title">Same work. Different terminal.</h2>
        <p>Persistent sessions, tabs and panes, and a status that shows which one needs you.</p>
      </section>
    </>
  );
}
