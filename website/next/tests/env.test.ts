import { describe, expect, it } from 'vitest';
import { parseEnv } from '@/lib/env';

describe('parseEnv', () => {
  it('requires SITE_URL in production', () => {
    expect(() => parseEnv({}, true)).toThrow(/SITE_URL is required/);
    expect(() => parseEnv({ SITE_URL: '' }, true)).toThrow(/SITE_URL is required/);
  });

  it('defaults to a local origin outside production', () => {
    expect(parseEnv({}, false)).toEqual({ siteUrl: 'http://127.0.0.1:8767', basePath: '', hostTarget: 'generic' });
  });

  it('accepts an origin with a base path', () => {
    expect(parseEnv({ SITE_URL: 'https://example.org', BASE_PATH: '/seyal', HOST_TARGET: 'github-pages' }, true)).toEqual({
      siteUrl: 'https://example.org',
      basePath: '/seyal',
      hostTarget: 'github-pages',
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
