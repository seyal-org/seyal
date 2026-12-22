// Markdown twins of the pages that matter outside the docs: /raw/<name>.md for home, features, download,
// security, faq, about and privacy. Built from the same typed registries the pages render (no scraping),
// so a twin cannot say what its page does not. The docs twins (site/raw-twin.ts) are separate and unchanged.
import { ABOUT_SOURCES, BUILT_WITH, NAME_ORIGIN, PRINCIPLES } from './about.ts';
import type { AnalyticsConfig } from './analytics/config.ts';
import { PRIVACY_LAST_UPDATED, STORED_KEYS, privacyModel } from './analytics/privacy.ts';
import { claim, claimChipLabel } from './claims.ts';
import { BUILD_COMMANDS, ISSUE_26_URL, RELEASES_URL, installOptions } from './download.ts';
import { FAQ, answerFor } from './faq.ts';
import { FEATURES } from './features.ts';
import { LICENSE_URL, REPO_URL } from './nav.ts';
import { deriveDownloadState, describeBuild, type ReleasesData } from './releases-schema.ts';
import { PRODUCT_DESCRIPTION } from './product.ts';
import { DISCLOSURE, SECURITY_POINTS } from './security-points.ts';
import { absoluteUrl, type SiteUrls } from './seo.ts';
import { sourceUrl } from './sources.ts';

export type RawPageContext = {
  readonly urls: SiteUrls;
  readonly releases: ReleasesData;
  readonly analytics: AnalyticsConfig;
};

export type RawPageName = 'home' | 'features' | 'download' | 'security' | 'faq' | 'about' | 'privacy';

/** Name, page route and twin title (the title equals the page's SEO title without the site name). */
export const RAW_PAGES: readonly { readonly name: RawPageName; readonly route: string; readonly title: string }[] = [
  { name: 'home', route: '/', title: 'Seyal' },
  { name: 'features', route: '/features/', title: 'Features' },
  { name: 'download', route: '/download/', title: 'Download' },
  { name: 'security', route: '/security/', title: 'Security and privacy' },
  { name: 'faq', route: '/faq/', title: 'FAQ' },
  { name: 'about', route: '/about/', title: 'About' },
  { name: 'privacy', route: '/privacy/', title: 'Privacy' },
];

export const rawPagePath = (name: RawPageName): string => `/raw/${name}.md`;

/** `website/src/content/docs/agents/coordination.md` or `agents.md` to the docs route. */
export const docsRouteOf = (file: string): string => {
  const slug = file.replace(/\.md$/, '');
  return slug === 'index' ? '/docs/' : `/docs/${slug}/`;
};

type Part = string | undefined | readonly Part[];
const flatten = (p: Part): string[] => (p === undefined ? [] : typeof p === 'string' ? [p] : p.flatMap(flatten));
const lines = (...parts: Part[]): string => `${flatten(parts).join('\n')}\n`;

/** One line that states where the build stands, from the release data. */
export function statusLine(releases: ReleasesData): string {
  const state = deriveDownloadState(releases.releases);
  const build = describeBuild(releases);
  const pub = releases.releases.find((r) => r.state === 'stable') ?? releases.releases.find((r) => r.state === 'beta');
  if (state === 'no-public-release') {
    return `Status: preview software for macOS on Apple Silicon. There is no public release yet; build from source. Describes build: ${build.label} (${build.note}).`;
  }
  return `Status: preview software for macOS on Apple Silicon. Latest public ${state === 'stable' ? 'release' : 'beta'}: ${pub?.tag ?? build.label}. Describes build: ${build.label}.`;
}

const link = (u: SiteUrls, label: string, route: string): string => `[${label}](${absoluteUrl(u, route)})`;

const home = (c: RawPageContext): string =>
  lines(
    '# Seyal',
    '',
    `> ${PRODUCT_DESCRIPTION}`,
    '',
    FAQ.find((f) => f.id === 'what-is-seyal')?.answer as string,
    '',
    statusLine(c.releases),
    '',
    '## Pages',
    '',
    [
      `- ${link(c.urls, 'Features', '/features/')}: what it does, with a status on each feature.`,
      `- ${link(c.urls, 'Download', '/download/')}: whether a public release exists, and how to build from source.`,
      `- ${link(c.urls, 'Documentation', '/docs/')}: the customer docs (Markdown twins at ${absoluteUrl(c.urls, '/raw/index.md')}).`,
      `- ${link(c.urls, 'Security and privacy', '/security/')}`,
      `- ${link(c.urls, 'FAQ', '/faq/')}`,
      `- [Source code](${REPO_URL}), Apache License 2.0.`,
    ],
  );

const features = (c: RawPageContext): string =>
  lines(
    '# Features',
    '',
    statusLine(c.releases),
    '',
    FEATURES.flatMap((f) => {
      const chip = f.claim ? claimChipLabel(claim(f.claim)) : undefined;
      return [
        `## ${f.title}${chip ? ` (${chip})` : ''}`,
        '',
        f.lead,
        '',
        ...f.body.flatMap((b) => [b, '']),
        ...(f.note ? [f.note, ''] : []),
        `Docs: ${link(c.urls, f.docsPath, docsRouteOf(f.docsPath))}`,
        '',
      ];
    }),
  );

const download = (c: RawPageContext): string => {
  const state = deriveDownloadState(c.releases.releases);
  const options = installOptions(state, c.releases.releases);
  const body =
    options.length === 0
      ? [
          'No public release yet. The December 16 download was withdrawn. The first public beta waits on signing, notarization and provenance.',
          '',
          `- Releases: ${RELEASES_URL}`,
          `- Issue: ${ISSUE_26_URL}`,
          '',
          '## Build from source',
          '',
          '```sh',
          BUILD_COMMANDS,
          '```',
        ]
      : options.flatMap((o) => [
          `## ${o.channel === 'stable' ? 'Stable' : 'Beta'}: ${o.tag}`,
          '',
          `Release: ${o.releaseUrl}`,
          '',
          '```sh',
          o.cask,
          '```',
          '',
          'Verify the download:',
          '',
          '```sh',
          o.verify,
          '```',
          '',
        ]);
  return lines('# Download', '', 'Seyal runs on Apple Silicon Macs (macOS). Intel Macs and Windows are not supported.', '', statusLine(c.releases), '', body);
};

const security = (c: RawPageContext): string =>
  lines(
    '# Security and privacy',
    '',
    'Seyal runs programs with your privileges. This page states what it protects and what it does not.',
    '',
    SECURITY_POINTS.map((p, i) => `${i + 1}. **${p.title}** ${p.body}${p.claim ? ` (${claimChipLabel(claim(p.claim))})` : ''}`),
    '',
    '## Report a vulnerability',
    '',
    DISCLOSURE.lines.map((l) => `- ${l}`),
    '',
    `Report privately: ${DISCLOSURE.reportUrl}`,
    `Policy: ${sourceUrl(DISCLOSURE.policyPath)}`,
    `Website privacy: ${absoluteUrl(c.urls, '/privacy/')}`,
  );

const faq = (c: RawPageContext): string => {
  const state = deriveDownloadState(c.releases.releases);
  return lines('# FAQ', '', FAQ.flatMap((f) => [`## ${f.question}`, '', answerFor(f, state), '']));
};

const about = (): string =>
  lines(
    '# About',
    '',
    `Seyal is released under the Apache License 2.0 (${LICENSE_URL}). The repository is ${REPO_URL}.`,
    '',
    BUILT_WITH.flatMap((b) => [`## ${b.title}`, '', b.body, '']),
    '## The name',
    '',
    `Seyal is Tamil for ${NAME_ORIGIN.meaning} (${NAME_ORIGIN.tamil}). ${NAME_ORIGIN.reading}`,
    '',
    '## For agents',
    '',
    'Every docs page and the main pages of this site have a Markdown twin under /raw/ (the page path followed by .md). /llms.txt is the index (the llms.txt proposal, which is a proposal and not a standard); /llms-full.txt is every docs page in one file (a community convention that the proposal does not define). The site is static and does not answer an Accept: text/markdown header: use the /raw/ URLs.',
    '',
    '## What it is for',
    '',
    PRINCIPLES.map((p) => `- **${p.title}.** ${p.body}`),
    '',
    'Sources:',
    '',
    ABOUT_SOURCES.map((s) => `- ${sourceUrl(s)}`),
  );

const privacy = (c: RawPageContext): string => {
  const m = privacyModel(c.analytics);
  return lines(
    '# Privacy',
    '',
    'The Seyal app collects no telemetry or analytics. This page covers the app and, separately, this website.',
    '',
    '## This website',
    '',
    m.headline,
    '',
    'Stored in your browser by this site:',
    '',
    STORED_KEYS.map((k) => `- \`${k.key}\`: ${k.holds}`),
    '',
    m.events.length > 0 && m.state !== 'off' ? ['Events it can send:', '', m.events.map((e) => `- \`${e.name}\`: ${e.collects}`), ''] : undefined,
    `Last updated: ${PRIVACY_LAST_UPDATED}. Full page: ${absoluteUrl(c.urls, '/privacy/')}`,
  );
};

const BUILDERS: Readonly<Record<RawPageName, (c: RawPageContext) => string>> = { home, features, download, security, faq, about: () => about(), privacy };

export const rawPage = (name: RawPageName, c: RawPageContext): string => BUILDERS[name](c);
