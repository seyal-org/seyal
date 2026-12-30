import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { ABOUT_SOURCES, NAME_ORIGIN, PRINCIPLES_SOURCE } from '@site/about.ts';
import { BUILD_COMMANDS, DOWNLOAD_SOURCES } from '@site/download.ts';
import { FAQ, answerFor } from '@site/faq.ts';
import { MILESTONES } from '@site/milestones.ts';
import { DISCLOSURE, SECURITY_POINTS } from '@site/security-points.ts';
import { sourceLabel, sourceUrl } from '@site/sources.ts';

const repo = join(process.cwd(), '..');
const BANNED =
  /\b(revolutionary|seamless(ly)?|supercharge|effortless|blazing(ly)?|lightning|game-changing|next-gen|powerful|robust|cutting-edge|unleash|magical?|ai-powered|10x|world-class|best-in-class|simply|just works|delightful|fast|lightweight)\b/i;

const allSources = [
  ...FAQ.flatMap((f) => f.sources),
  ...SECURITY_POINTS.flatMap((p) => p.sources),
  ...MILESTONES.map((m) => m.source),
  ...ABOUT_SOURCES,
  PRINCIPLES_SOURCE,
  DISCLOSURE.policyPath,
  ...Object.values(DOWNLOAD_SOURCES),
];

describe('sources', () => {
  it('every cited repository path exists', () => {
    for (const p of new Set(allSources)) expect(existsSync(join(repo, p)), p).toBe(true);
  });
  it('builds links and short labels', () => {
    expect(sourceUrl('docs/security.md')).toBe('https://github.com/seyal-org/seyal/blob/main/docs/security.md');
    expect(sourceLabel('website/src/content/docs/start/install.md')).toBe('start/install.md');
    expect(sourceLabel('docs/security.md')).toBe('docs/security.md');
  });
});

describe('faq', () => {
  it('has unique ids, a source for every answer and 17 questions', () => {
    expect(new Set(FAQ.map((f) => f.id)).size).toBe(FAQ.length);
    expect(FAQ).toHaveLength(17);
    for (const f of FAQ) expect(f.sources.length, f.id).toBeGreaterThan(0);
  });
  it('uses no banned word in any answer for any state', () => {
    for (const f of FAQ)
      for (const s of ['no-public-release', 'prerelease-available', 'stable'] as const) {
        expect(answerFor(f, s), `${f.id}/${s}`).not.toMatch(BANNED);
        expect(f.question).not.toMatch(BANNED);
      }
  });
  it('offers a download only while a release is public', () => {
    const f = FAQ.find((x) => x.id === 'can-i-download');
    expect(f).toBeDefined();
    expect(answerFor(f!, 'no-public-release')).toMatch(/lists no public release/);
    expect(answerFor(f!, 'stable')).not.toMatch(/no public release|withdrawn/);
  });
  it('keeps answers as plain text with no markup outside code spans', () => {
    for (const f of FAQ) expect(answerFor(f, 'stable').replace(/`[^`]*`/g, '')).not.toMatch(/[<>]/);
  });
});

describe('security points', () => {
  it('has twelve points, each with sources, and no certification claim', () => {
    expect(SECURITY_POINTS).toHaveLength(12);
    for (const p of SECURITY_POINTS) {
      expect(p.sources.length, p.id).toBeGreaterThan(0);
      expect(`${p.title} ${p.body}`).not.toMatch(BANNED);
      expect(`${p.title} ${p.body}`).not.toMatch(/certif|soc ?2|iso ?27001|compliant|audited by|pen-?test/i);
    }
  });
  it('states what is not provided and quotes SECURITY.md numbers', () => {
    expect(SECURITY_POINTS.find((p) => p.id === 'not-provided')?.body).toMatch(/does not sandbox/);
    const policy = readFileSync(join(repo, 'SECURITY.md'), 'utf8');
    expect(policy).toMatch(/within 7 days/);
    expect(policy).toMatch(/within 14 days/);
    expect(DISCLOSURE.lines.join(' ')).toMatch(/7 days/);
    expect(DISCLOSURE.lines.join(' ')).toMatch(/14 days/);
    expect(policy).toContain(DISCLOSURE.reportUrl);
  });
  it('matches the 30-day token limit in docs/security.md', () => {
    expect(readFileSync(join(repo, 'docs/security.md'), 'utf8')).toMatch(/max 30 days/);
  });
});

describe('download page text', () => {
  it('uses no banned word in the build commands', () => {
    expect(BUILD_COMMANDS).not.toMatch(BANNED);
  });
});

describe('about', () => {
  it('names the origin as Tamil for action', () => {
    expect(NAME_ORIGIN.meaning).toBe('action');
    expect(NAME_ORIGIN.romanised).toBe('seyal');
  });
});
