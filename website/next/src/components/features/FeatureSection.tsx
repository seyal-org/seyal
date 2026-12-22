import Link from 'next/link';
import { loadEnv } from '@/lib/env';
import { DEMO_BY_ID } from '@site/feature-demos.ts';
import { PLATFORM_ROWS, SHOT_COMMIT, docsHref, type Feature } from '@site/features.ts';
import { DemoPlayer } from './DemoPlayer';
import { StatusChip } from './StatusChip';
import styles from './Features.module.css';

/** One feature: heading, copy, a status chip, a docs link and a labelled sample preview. Server component. */
export function FeatureSection({ feature: f }: { feature: Feature }) {
  const { basePath } = loadEnv();
  const demo = f.demo ? DEMO_BY_ID.get(f.demo) : undefined;
  if (f.demo && !demo) throw new Error(`feature ${f.id}: unknown demo ${f.demo}`);
  const sources = [f.docsPath, ...(f.moreDocs ?? [])];
  const hasPreview = f.preview !== 'none';
  return (
    <section className={styles.feat} id={f.id} aria-labelledby={`${f.id}-h`}>
      <div className={styles.split}>
        <div className={`${styles.card} ${styles.copy} ${hasPreview ? '' : styles.wide}`}>
          <div className={styles.featHead}>
            <StatusChip status={f.status} />
            <Link className={styles.textlink} href={docsHref(f.docsPath)}>
              Source: {f.docsPath}
            </Link>
          </div>
          <h2 id={`${f.id}-h`}>
            {f.title}
            <span>{f.lead}</span>
          </h2>
          {f.body.map((p) => (
            <p key={p}>{p}</p>
          ))}
          {f.note ? <p className={styles.note}>{f.note}</p> : null}
          {f.link ? (
            <p className={styles.row}>
              <a className={styles.btn} href={f.link.href}>
                {f.link.label}
              </a>
            </p>
          ) : null}
        </div>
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
            <p className={styles.srcline}>
              Source:{' '}
              {sources.map((s, i) => (
                <span key={s}>
                  {i > 0 ? ', ' : ''}
                  <Link href={docsHref(s)}>{s}</Link>
                </span>
              ))}
            </p>
          </div>
        ) : null}
        {f.preview === 'table' ? (
          <div className={`${styles.card} ${styles.panel} ${styles.demoCol}`}>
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
          </div>
        ) : null}
      </div>
      {f.shots ? (
        <div className={`${styles.shots} ${f.shots.length === 1 ? styles.shots1 : ''}`}>
          {f.shots.map((s) => (
            <figure key={s.file} className={`${styles.card} ${styles.fig}`}>
              <a href={`${basePath}/images/features/${s.file}-1600.jpg`}>
                {/* eslint-disable-next-line @next/next/no-img-element -- static export, images are pre-scaled */}
                <img
                  src={`${basePath}/images/features/${s.file}-1600.jpg`}
                  srcSet={`${basePath}/images/features/${s.file}-600.jpg 600w, ${basePath}/images/features/${s.file}-1600.jpg 1600w`}
                  sizes={f.shots && f.shots.length > 1 ? '(max-width: 900px) 100vw, 33vw' : '(max-width: 900px) 100vw, 1056px'}
                  alt={s.alt}
                  width={1600}
                  height={900}
                  loading="lazy"
                  decoding="async"
                />
              </a>
              <figcaption>
                {s.caption} Synthetic sample from the offscreen scene runner (<code>docs/screens/{s.file}.png</code> at {SHOT_COMMIT}), unretouched. The image opens full size.
              </figcaption>
            </figure>
          ))}
        </div>
      ) : null}
    </section>
  );
}
