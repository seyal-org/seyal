import { mkdtempSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { CLAIMS, claimChipLabel, claimsSchema, claim, type Claim } from '@site/claims.ts';
import { assertClaims, type ClaimsContext, checkClaims, checkUse, sectionOf, slug } from '@site/claims-check.ts';
import { DOCS_RELEASE, DOCS_ROOT } from '@site/docs-source.ts';
import { releasePinTag } from '@site/claims-context.ts';

// The docs carry a "Not in release" marker only while something is unreleased, so the rule is tested on a fixture page.
const FIXTURES = mkdtempSync(join(tmpdir(), 'seyal-claims-'));
writeFileSync(join(FIXTURES, 'fixture.md'), `# T\n## Check the bell\nNew. (**Not in release ${DOCS_RELEASE}**)\n## Other\nx\n`);
const ctx: ClaimsContext = { docsRoot: FIXTURES, pinTag: null, docsRelease: DOCS_RELEASE };
const base: Claim = {
  id: 'fixture',
  text: 'A fixture claim.',
  status: 'development',
  source: 'fixture.md#check-the-bell',
};
const errorsFor = (c: Partial<Claim>, over: Partial<typeof ctx> = {}) =>
  checkClaims([claimsSchema.parse([{ ...base, ...c }])[0] as Claim], { ...ctx, ...over });

describe('claims registry', () => {
  it('the real registry passes every rule against the real docs', () => {
    expect(() => assertClaims(CLAIMS, { ...ctx, docsRoot: DOCS_ROOT }, [{ id: 'feature-attention', surface: 'home' }])).not.toThrow();
  });

  it('DOCS_RELEASE is the release the release-status page describes', () => {
    const page = readFileSync(join(DOCS_ROOT, 'help', 'release-status.md'), 'utf8');
    expect(page).toContain(`release **${DOCS_RELEASE}**`);
  });

  it('the release pin is the current beta, and no claim is pinned to it, since the pin moves with each release', () => {
    expect(releasePinTag()).toBe('v0.0.1-beta.6');
    expect(CLAIMS.some((c) => c.status === 'shipped')).toBe(false);
  });

  it('fails a shipped claim whose since differs from the release pin (failing fixture)', () => {
    expect(errorsFor({ status: 'shipped', since: 'v2026.12.16' }, { pinTag: 'v2027.01.05' })[0]).toMatch(
      /release pin is v2027/,
    );
    expect(errorsFor({ status: 'shipped', since: 'v2026.12.16' })[0]).toMatch(/release pin is none/);
    expect(errorsFor({ status: 'shipped' })[0]).toMatch(/needs since/);
    expect(errorsFor({ status: 'shipped', since: 'v2026.12.16' }, { pinTag: 'v2026.12.16' })).toEqual([]);
  });

  it('fails a planned claim rendered outside Release status and Changelog', () => {
    const planned = [{ ...base, status: 'planned' as const }];
    expect(checkUse(planned, [{ id: 'fixture', surface: 'home' }])[0]).toMatch(/planned claim cannot be shown on home/);
    expect(checkUse(planned, [{ id: 'fixture', surface: 'features' }])).toHaveLength(1);
    expect(checkUse(planned, [{ id: 'fixture', surface: 'release-status' }])).toEqual([]);
    expect(checkUse(planned, [{ id: 'fixture', surface: 'changelog' }])).toEqual([]);
    expect(checkUse([], [{ id: 'ghost', surface: 'home' }])[0]).toMatch(/not in the registry/);
  });

  it('fails an experimental claim without both tested and notTested', () => {
    expect(errorsFor({ status: 'experimental' })[0]).toMatch(/both tested and notTested/);
    expect(errorsFor({ status: 'experimental', tested: 'unit tests' })[0]).toMatch(/both tested and notTested/);
    expect(errorsFor({ status: 'experimental', notTested: 'live agents' })[0]).toMatch(/both tested and notTested/);
    expect(errorsFor({ status: 'experimental', tested: 'unit tests', notTested: 'live agents' })).toEqual([]);
  });

  it('fails a preview claim whose source section lacks "Not in release <pin>"', () => {
    expect(errorsFor({ source: 'fixture.md#other' })[0]).toMatch(/Not in release 0\.0\.1-beta\.6/);
    expect(errorsFor({}, { docsRelease: '2030.01.01' })[0]).toMatch(/Not in release 2030.01.01/);
  });

  it('fails a missing source file and a missing anchor', () => {
    expect(errorsFor({ source: 'terminal/nope.md' })[0]).toMatch(/does not exist/);
    expect(errorsFor({ source: 'fixture.md#no-such-heading' })[0]).toMatch(
      /anchor #no-such-heading not found/,
    );
  });

  it('rejects unknown keys, bad ids and duplicates in the schema', () => {
    expect(() => claimsSchema.parse([{ ...base, extra: 1 }])).toThrow();
    expect(() => claimsSchema.parse([{ ...base, id: 'Bad Id' }])).toThrow();
    expect(() => claimsSchema.parse([base, base])).toThrow(/duplicate claim/);
    expect(() => claimsSchema.parse([{ ...base, since: '2026.12.16' }])).toThrow();
  });

  it('chip labels and lookup', () => {
    expect(claimChipLabel(base)).toBe('Development build');
    expect(claimChipLabel(claim('feature-attention'))).toBe('Experimental');
    expect(claimChipLabel({ ...base, status: 'shipped', since: 'v2026.12.16' })).toBe('Shipped in v2026.12.16');
    expect(() => claim('ghost')).toThrow(/unknown claim/);
  });

  it('slug and sectionOf follow the renderer anchors', () => {
    expect(slug('Check the bell')).toBe('check-the-bell');
    const md = '# T\n## A\nx\n### A1\ny\n## B\nz\n';
    expect(sectionOf(md, 'a')).toBe('## A\nx\n### A1\ny');
    expect(sectionOf(md, 'zzz')).toBeNull();
  });

  it('only ClaimChip may turn a claim into chip text, and chips are rendered through it', () => {
    const walk = (dir: string): string[] =>
      readdirSync(dir).flatMap((f) => {
        const p = join(dir, f);
        return statSync(p).isDirectory() ? walk(p) : /\.(tsx?|mjs)$/.test(f) ? [p] : [];
      });
    const users = walk(join(process.cwd(), 'src')).filter((p) => readFileSync(p, 'utf8').includes('claimChipLabel'));
    expect(users.map((p) => p.replace(process.cwd() + '/', ''))).toEqual(['src/components/ClaimChip.tsx']);
  });
});
