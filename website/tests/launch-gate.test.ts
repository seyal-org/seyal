import { describe, expect, it } from 'vitest';
// @ts-expect-error plain .mjs script without types
import { checkLaunchGate, isProductionHost } from '../scripts/launch-gate.mjs';
import { PUBLIC_LANGS } from '@site/public-langs.ts';

const some = [
  { code: 'a', reviewed: true },
  { code: 'b', reviewed: false },
];
const all = [{ code: 'a', reviewed: true }];

describe('launch gate', () => {
  it('lets only the canonical brand and its source word through without a review', () => {
    const unreviewed = PUBLIC_LANGS.filter((e) => !e.reviewed && !['en', 'ta'].includes(e.code));
    expect(checkLaunchGate({ SITE_URL: 'https://seyal.sh' }).ok).toBe(unreviewed.length === 0);
    expect(checkLaunchGate({ SITE_URL: 'https://seyal.sh' }, PUBLIC_LANGS.map((e) => ({ ...e, reviewed: true }))).ok).toBe(true);
    expect(checkLaunchGate({ SITE_URL: 'https://seyal.sh' }, [{ code: 'ta', lang: 'ta', text: 'different', reviewed: false }]).ok).toBe(false);
  });
  it('treats custom domains as production and previews, interim and local hosts as not', () => {
    expect(isProductionHost('https://seyal.sh')).toBe(true);
    for (const u of ['http://127.0.0.1:8768', 'https://example.org', 'https://seyal-org.github.io', 'https://x.pages.dev', 'https://x.vercel.app', 'https://x.netlify.app', undefined, 'nonsense']) {
      expect(isProductionHost(u), String(u)).toBe(false);
    }
  });
  it('fails a production host with an unreviewed entry', () => {
    const r = checkLaunchGate({ SITE_URL: 'https://seyal.sh' }, some);
    expect(r.ok).toBe(false);
    expect(r.message).toContain('b');
  });
  it('passes when every entry is reviewed, on a non-production host, or with the explicit override', () => {
    expect(checkLaunchGate({ SITE_URL: 'https://seyal.sh' }, all).ok).toBe(true);
    expect(checkLaunchGate({ SITE_URL: 'https://seyal-org.github.io' }, some).ok).toBe(true);
    const o = checkLaunchGate({ SITE_URL: 'https://seyal.sh', ALLOW_UNREVIEWED_LANGS: '1' }, some);
    expect(o.ok).toBe(true);
    expect(o.message).toContain('OVERRIDDEN');
  });
});
