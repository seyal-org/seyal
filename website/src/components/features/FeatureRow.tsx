import Link from 'next/link';
import { loadEnv } from '@/lib/env';
import { DEMO_BY_ID } from '@site/feature-demos.ts';
import { PLATFORM_ROWS, docsHref, type Feature } from '@site/features.ts';
import { docTitle } from '@site/docs-content.ts';
import { DemoPlayer } from './DemoPlayer';
import { ClaimChip } from '@/components/ClaimChip';
import { AppPicture } from '@/components/scenes/AppPicture';
import { appImage, imageIdForScreen } from '@site/images.ts';
import styles from './Features.module.css';

/**
 * One feature as a row: its title, one line and its status always show. The detail (what it does, its limits, a sample
 * transcript, the docs it comes from) opens under it. All of it is in the HTML, so it reads and finds without script.
 */
export function FeatureRow({ feature: f }: { feature: Feature }) {
  const { basePath } = loadEnv();
  const demo = f.demo ? DEMO_BY_ID.get(f.demo) : undefined;
  if (f.demo && !demo) throw new Error(`feature ${f.id}: unknown demo ${f.demo}`);
  const sources = [f.docsPath, ...(f.moreDocs ?? [])];
  return (
    <details className={styles.frow} id={f.id}>
      <summary>
        <h3 id={`${f.id}-h`}>
          {f.title}
          <span>{f.lead}</span>
        </h3>
        {f.claim ? <ClaimChip id={f.claim} surface="features" /> : null}
      </summary>
      <div className={styles.more}>
        {f.body.map((p) => (
          <p key={p}>{p}</p>
        ))}
        {f.note ? <p className={styles.note}>{f.note}</p> : null}
        {f.link ? (
          <p className={styles.rowBtn}>
            <a className={styles.btn} href={f.link.href}>
              {f.link.label}
            </a>
          </p>
        ) : null}
        {f.preview === 'table' ? (
          <table className={styles.kv}>
            <caption className="sr-only">Platform coverage</caption>
            <thead>
              <tr>
                <th scope="col">Environment</th>
                <th scope="col">Current coverage</th>
              </tr>
            </thead>
            <tbody>
              {PLATFORM_ROWS.map(([env, cov]) => (
                <tr key={env}>
                  <th scope="row">{env}</th>
                  <td>{cov}</td>
                </tr>
              ))}
            </tbody>
          </table>
        ) : null}
        {demo ? (
          <div className={styles.demoCol}>
            <DemoPlayer def={demo} />
            {f.what ? (
              <ul className={styles.what} aria-label="What and which command">
                {f.what.map(([label, cmd]) => (
                  <li key={label}>
                    {label}
                    <br />
                    <code>{cmd}</code>
                  </li>
                ))}
              </ul>
            ) : null}
          </div>
        ) : null}
        {f.shots ? (
          <div className={styles.shots}>
            {f.shots.map((s) => (
              <figure key={s.file} className={styles.fig}>
                <a href={`${basePath}/${appImage(imageIdForScreen(s.file)).fallback}`}>
                  <AppPicture id={imageIdForScreen(s.file)} alt={s.alt} sizes="(max-width: 900px) 100vw, 360px" />
                </a>
                <figcaption>{s.caption}</figcaption>
              </figure>
            ))}
          </div>
        ) : null}
        <p className={styles.srcline}>
          Source:{' '}
          {sources.map((s, i) => (
            <span key={s}>
              {i > 0 ? ', ' : ''}
              <Link prefetch={false} href={docsHref(s)}>
                {docTitle(s)}
              </Link>
            </span>
          ))}
        </p>
      </div>
    </details>
  );
}
