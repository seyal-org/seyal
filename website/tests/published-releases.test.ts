// @vitest-environment node

import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { parse } from 'yaml';
import { publishedStateTable } from '@site/published-releases.ts';
import { buildReleasesData } from '@site/releases-build.ts';
import { deriveDownloadState, describeBuild } from '@site/releases-schema.ts';

const beta = 'v0.2.0-beta.10';
const stable = 'v0.2.0';
const workflowPath = new URL('../../.github/workflows/pages.yml', import.meta.url);
type Step = { name?: string; run?: string; shell?: string; uses?: string };
type Job = { if?: string; steps: Step[] };
const workflow: { on: Record<string, unknown>; jobs: Record<string, Job> & { deploy: Job } } =
  parse(readFileSync(workflowPath, 'utf8'));
const publication = (tag: string, extra: Record<string, unknown> = {}) => ({
  tag_name: tag,
  html_url: `https://github.com/seyal-org/seyal/releases/tag/${tag}`,
  published_at: '2026-12-26T10:00:00Z',
  draft: false,
  prerelease: tag.includes('-beta.'),
  assets: [`Seyal-${tag.slice(1)}-darwin-arm64.app.zip`, 'SHA256SUMS', 'seyal.rb'].map(
    (name) => ({ name, state: 'uploaded', size: 123 }),
  ),
  ...extra,
});

describe('deployment publication evidence', () => {
  it('allows the tagged commit before and after publication, and prefers beta.10 to beta.9', () => {
    const earlier = 'v0.2.0-beta.9';
    const tags = [beta, earlier];
    const git = {
      tags: () => tags,
      tagInfo: () => ({ commit: 'abcdef012', date: '2026-12-26' }),
      head: () => 'abcdef012',
    };
    expect(buildReleasesData(git, {}).releases).toEqual([]);
    const evidence = publishedStateTable([publication(beta), publication(earlier)], new Set(tags), beta, {});
    expect(buildReleasesData(git, evidence).releases.map(({ tag, state }) => [tag, state])).toEqual([
      [beta, 'beta'],
      [earlier, 'beta'],
    ]);
  });

  it('recognizes a stable release from its published assets', () => {
    expect(publishedStateTable([publication(stable)], new Set([stable]), stable, {})[stable]?.state).toBe('stable');
  });

  it.each([
    { draft: true },
    { prerelease: false },
    { html_url: 'https://example.org/other-release' },
    { assets: [] },
    { published_at: null },
  ])('rejects invalid publication evidence %j for the release being deployed', (extra) => {
    expect(() => publishedStateTable([publication(beta, extra)], new Set([beta]), beta, {})).toThrow(/lacks/);
  });

  it('limits public claims to reachable tags and honors a recorded withdrawal', () => {
    const tracked = { [beta]: { state: 'withdrawn' as const } };
    expect(publishedStateTable([publication(beta), publication(stable)], new Set([beta]), undefined, tracked)).toEqual(tracked);
    expect(() => publishedStateTable([publication(stable)], new Set([beta]), stable, {})).toThrow(/reachable/);
  });

  it('refuses to redeploy an older tag after a newer release is published', () => {
    const later = publication(stable, { published_at: '2026-12-27T10:00:00Z' });
    expect(() => publishedStateTable([publication(beta), later], new Set([beta]), beta, {})).toThrow(/superseded/);
    const nextStable = publication('v0.3.0', { published_at: '2026-12-27T10:00:00Z' });
    expect(() => publishedStateTable([publication(stable), nextStable], new Set([stable]), stable, {})).toThrow(/superseded/);
    const nextBeta = publication('v0.3.0-beta.1', { published_at: '2026-12-27T10:00:00Z' });
    expect(() => publishedStateTable([publication(beta), nextBeta], new Set([beta]), beta, {})).toThrow(/superseded/);
  });

  it('deploys the latest stable tag after a newer beta, and names that tag as the described build', () => {
    const nextBeta = 'v0.3.0-beta.1';
    const tags = [stable, nextBeta];
    const evidence = publishedStateTable(
      [publication(stable), publication(nextBeta, { published_at: '2026-12-27T10:00:00Z' })], new Set(tags), stable, {},
    );
    const git = {
      tags: () => tags,
      tagInfo: (tag: string) => ({ commit: 'abcdef012', date: tag === stable ? '2026-12-26' : '2026-12-27' }),
      head: () => 'abcdef012',
    };
    const data = buildReleasesData(git, evidence, { deployTag: stable });
    expect(data.releases.map(({ tag }) => tag)).toEqual([nextBeta, stable]);
    expect(deriveDownloadState(data.releases)).toBe('stable');
    expect(describeBuild(data).label).toBe(stable);
    expect(describeBuild(buildReleasesData(git, evidence)).label).toBe(nextBeta);
    expect(() => buildReleasesData(git, evidence, { deployTag: 'v9.9.9' })).toThrow(/deployTag/);
  });

  it('refuses a stable tag from a checkout that lacks the newer beta, as in a re-run of an old release', () => {
    const later = publication('v0.3.0-beta.1', { published_at: '2026-12-27T10:00:00Z' });
    expect(() => publishedStateTable([publication(stable), later], new Set([stable]), stable, {})).toThrow(/superseded/);
  });

  it('records the deployed tag in the release data the site is built from', () => {
    const dir = mkdtempSync(join(tmpdir(), 'seyal-deploy-tag-'));
    try {
      const evidence = join(dir, 'published.json');
      const out = join(dir, 'releases.json');
      writeFileSync(evidence, JSON.stringify([publication('v1.0.0')]));
      execFileSync('node', ['scripts/make-releases.mjs', '--out', out], {
        stdio: 'ignore',
        env: { ...process.env, SITE_RELEASE_TAG: 'v1.0.0', SITE_PUBLISHED_RELEASES: evidence },
      });
      expect(JSON.parse(readFileSync(out, 'utf8')).deployTag).toBe('v1.0.0');
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

it('runs the Pages publication step with paginated API results and stops on an API failure', () => {
  const step = workflow.jobs.deploy.steps.find((step) => step.name === 'Read publication evidence from GitHub');
  expect(step?.shell).toBe('bash');
  expect(step?.run).toBeTypeOf('string');
  const runnerTemp = mkdtempSync(join(tmpdir(), 'seyal-pages-evidence-'));
  const githubEnv = join(runnerTemp, 'github-env');
  const evidence = join(runnerTemp, 'site-releases.json');
  const published = publication(beta);
  const otherPage = publication(stable);
  const input = [[{ ...published, body: 'release notes' }], [publication('v2026.12.26', { draft: true }), otherPage]];
  try {
    const run = (apiStatus: string, stdout: string) => spawnSync('bash', ['-euo', 'pipefail', '-c', `
      gh() {
        [ "$#" = 4 ] && [ "$*" = "api --paginate --slurp repos/seyal-org/seyal/releases?per_page=100" ] || return 2
        printf '%s\\n' "$TEST_GH_STDOUT"
        return "$TEST_GH_STATUS"
      }
      ${step?.run}
    `], {
      encoding: 'utf8',
      env: {
        ...process.env,
        RUNNER_TEMP: runnerTemp,
        GITHUB_ENV: githubEnv,
        GITHUB_REPOSITORY: 'seyal-org/seyal',
        TEST_GH_STDOUT: stdout,
        TEST_GH_STATUS: apiStatus,
      },
    });
    const success = run('0', JSON.stringify(input));
    expect(success.status, success.stderr).toBe(0);
    expect(JSON.parse(readFileSync(evidence, 'utf8'))).toEqual([published, otherPage]);
    expect(readFileSync(githubEnv, 'utf8')).toBe(`SITE_PUBLISHED_RELEASES=${evidence}\n`);
    rmSync(githubEnv);
    const failure = run('1', JSON.stringify([[]]));
    expect(failure.status, failure.stderr).toBe(1);
    expect(existsSync(githubEnv)).toBe(false);
  } finally {
    rmSync(runnerTemp, { recursive: true, force: true });
  }
});

it('deploys from a release or by hand for a named tag, only from main and with the production readiness switch', () => {
  expect(Object.keys(workflow.on).sort()).toEqual(['workflow_call', 'workflow_dispatch']);
  for (const trigger of Object.values(workflow.on)) {
    expect(trigger).toMatchObject({ inputs: { release_tag: { required: true, type: 'string' } } });
  }
  expect(workflow.jobs.deploy.if).toContain("github.ref == 'refs/heads/main'");
  expect(workflow.jobs.deploy.if).toContain("vars.CLOUDFLARE_PRODUCTION_READY == '1'");
  const path = new URL('../../.github/workflows/release.yml', import.meta.url);
  const release: { jobs: { website: { needs: string; if: string; uses: string } } } = parse(readFileSync(path, 'utf8'));
  expect(release.jobs.website).toMatchObject({
    needs: 'publish',
    if: "inputs.channel == 'beta' || inputs.channel == 'stable'",
    uses: './.github/workflows/pages.yml',
  });
});

it('publishes only the website: read-only token, no app build and no release step', () => {
  expect(Object.keys(workflow.jobs)).toEqual(['deploy']);
  const { permissions, steps } = workflow.jobs.deploy as unknown as {
    permissions: Record<string, string>;
    steps: { run?: string; uses?: string; with?: { command?: string } }[];
  };
  expect(permissions).toEqual({ contents: 'read', issues: 'read' });
  expect(steps.map((step) => step.run ?? '').join('\n')).not.toMatch(/\b(cargo|make|codesign|notarytool)\b|gh release/);
  const upload = steps.find((step) => step.uses?.startsWith('cloudflare/wrangler-action@'));
  expect(upload?.with?.command).toMatch(/^pages deploy website\/out /);
});

it('keeps the site build on the deploy runner and validates the project before upload', () => {
  const steps = Object.values(workflow.jobs).flatMap((job) => job.steps);
  expect(steps.filter((step) => step.uses?.includes('artifact'))).toEqual([]);
  const deploy = workflow.jobs.deploy.steps;
  const build = deploy.findIndex((step) => step.run === 'npm run build');
  const preflight = deploy.findIndex((step) => step.name === 'Validate deployment configuration');
  const upload = deploy.findIndex((step) => step.uses?.startsWith('cloudflare/wrangler-action@'));
  expect(build).toBeGreaterThanOrEqual(0);
  expect(preflight).toBeGreaterThan(build);
  expect(upload).toBeGreaterThan(preflight);
});
