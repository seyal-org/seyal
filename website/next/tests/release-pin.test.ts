import { describe, expect, it } from 'vitest';
import { RELEASE_PIN, describeBuild, parseReleasePin } from '@site/release-pin.ts';

describe('release pin', () => {
  it('describes a development build with ref and commit', () => {
    expect(describeBuild(parseReleasePin({ kind: 'development', ref: 'main', commit: 'abc1234' }))).toEqual({
      label: 'main @ abc1234',
      note: 'development build, not a public release',
    });
  });

  it('describes a release by its tag', () => {
    expect(describeBuild(parseReleasePin({ kind: 'release', tag: 'v2026.12.16' })).label).toBe('v2026.12.16');
  });

  it('rejects malformed pins', () => {
    expect(() => parseReleasePin({ kind: 'release', tag: '2026.12.16' })).toThrow();
    expect(() => parseReleasePin({ kind: 'development', ref: 'main', commit: 'XYZ' })).toThrow();
    expect(() => parseReleasePin({ kind: 'development', ref: 'main', commit: 'abc1234', extra: 1 })).toThrow();
    expect(() => parseReleasePin({ kind: 'nightly' })).toThrow();
  });

  it('ships a valid pin constant', () => {
    expect(parseReleasePin(RELEASE_PIN)).toEqual(RELEASE_PIN);
  });
});
