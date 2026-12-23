import { describe, expect, it } from 'vitest';
import { parseEnv } from '@/lib/env';

describe('parseEnv', () => {
  it('requires SITE_URL in production', () => {
    expect(() => parseEnv({}, true)).toThrow(/SITE_URL is required/);
    expect(() => parseEnv({ SITE_URL: '' }, true)).toThrow(/SITE_URL is required/);
  });

  it('defaults to a local origin outside production', () => {
    expect(parseEnv({}, false)).toEqual({ siteUrl: 'http://127.0.0.1:8767', basePath: '', hostTarget: 'generic', verification: {} });
  });

  it('accepts an origin with a base path', () => {
    expect(parseEnv({ SITE_URL: 'https://example.org', BASE_PATH: '/seyal', HOST_TARGET: 'github-pages' }, true)).toEqual({
      siteUrl: 'https://example.org',
      basePath: '/seyal',
      hostTarget: 'github-pages',
      verification: {},
    });
  });

  it.each(['/seyal/', 'seyal', '//x', '/a b'])('rejects BASE_PATH %j', (bp) => {
    expect(() => parseEnv({ SITE_URL: 'https://example.org', BASE_PATH: bp }, true)).toThrow(/BASE_PATH/);
  });

  it('rejects a SITE_URL with a path, a non-http scheme and an unknown host target', () => {
    expect(() => parseEnv({ SITE_URL: 'https://example.org/seyal' }, true)).toThrow(/origin only/);
    expect(() => parseEnv({ SITE_URL: 'ftp://example.org' }, true)).toThrow(/Invalid site configuration/);
    expect(() => parseEnv({ SITE_URL: 'https://example.org', HOST_TARGET: 'moon' }, true)).toThrow(/HOST_TARGET/);
  });
});

describe('search engine verification tokens', () => {
  const base = { SITE_URL: 'https://example.org' };
  it('are absent unless set', () => {
    expect(parseEnv(base, true).verification).toEqual({});
    expect(parseEnv({ ...base, GOOGLE_SITE_VERIFICATION: '', BING_SITE_VERIFICATION: '' }, true).verification).toEqual({});
  });
  it('are passed through when set', () => {
    expect(parseEnv({ ...base, GOOGLE_SITE_VERIFICATION: 'abcDEF123_-xyz', BING_SITE_VERIFICATION: '0123456789ABCDEF' }, true).verification).toEqual({
      google: 'abcDEF123_-xyz',
      bing: '0123456789ABCDEF',
    });
  });
  it('reject anything that is not a bare token', () => {
    expect(() => parseEnv({ ...base, GOOGLE_SITE_VERIFICATION: '"><script>' }, true)).toThrow(/GOOGLE_SITE_VERIFICATION/);
    expect(() => parseEnv({ ...base, BING_SITE_VERIFICATION: 'short' }, true)).toThrow(/BING_SITE_VERIFICATION/);
  });
});
