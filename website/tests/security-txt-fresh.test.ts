// @vitest-environment node
import { describe, expect, it } from 'vitest';
// @ts-expect-error plain .mjs without types
import { freshnessProblems } from '../scripts/check-security-txt-fresh.mjs';

const now = new Date('2027-01-01T00:00:00Z');
const file = (days: number) => `Contact: https://example.org/report\nExpires: ${new Date(now.getTime() + days * 864e5).toISOString()}\n`;

describe('security.txt freshness', () => {
  it('passes a file with more than 30 days left', () => {
    expect(freshnessProblems(file(300), now)).toEqual([]);
    expect(freshnessProblems(file(31), now)).toEqual([]);
  });
  it('fails one that expires within 30 days or already expired', () => {
    expect(freshnessProblems(file(29), now).join()).toMatch(/expires in 29 days/);
    expect(freshnessProblems(file(-1), now).join()).toMatch(/expired/);
  });
  it('fails a missing or invalid Expires', () => {
    expect(freshnessProblems('Contact: x\n', now)).toEqual(['no Expires field']);
    expect(freshnessProblems('Expires: soon\n', now).join()).toMatch(/not a date/);
  });
});
