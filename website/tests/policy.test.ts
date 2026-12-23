import { mkdirSync, mkdtempSync, readFileSync, existsSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  emitSite,
  headersFile,
  inlineScriptHashes,
  injectMetaCsp,
  nginxConf,
  redirectStub,
  redirectsFile,
  scriptHash,
  stubScript,
  vercelJson,
  type EmitInput,
} from '@site/emit.ts';
import { META_CSP_UNSUPPORTED, REDIRECTS, SECURITY_HEADERS, headerCsp, metaCsp } from '@site/policy.ts';

const fixture: EmitInput = {
  siteUrl: 'https://example.org',
  basePath: '',
  redirects: [
    { from: '/start/overview/', to: '/docs/start/overview/', status: 301 },
    { from: '/about-us/', to: '/about/', status: 302 },
  ],
};
const based: EmitInput = { ...fixture, basePath: '/seyal' };
const withAnalytics: EmitInput = { ...fixture, connectSrc: ['https://stats.example.test'] };
const withRaw: EmitInput = { ...fixture, rawCanonicals: [{ path: '/raw/start/overview.md', canonical: 'https://example.org/docs/start/overview/' }] };
const golden = (name: string) => `./golden/${name}`;

describe('CSP', () => {
  const csp = metaCsp(['sha256-bbb=', 'sha256-aaa=', 'sha256-aaa='], { upgradeInsecure: true });

  it('is strict: no unsafe keywords, scripts only from self and hashes', () => {
    expect(csp).not.toMatch(/'unsafe-|\*/);
    // The one allowance: WebAssembly compilation for the search engine (no eval, no inline script).
    expect(csp).toContain("script-src 'self' 'wasm-unsafe-eval' 'sha256-aaa=' 'sha256-bbb='");
    expect(csp).toContain("default-src 'self'");
    expect(csp).toContain("object-src 'none'");
    expect(csp).toContain('upgrade-insecure-requests');
  });

  it('never carries a directive that a meta tag ignores', () => {
    for (const d of META_CSP_UNSUPPORTED) expect(csp).not.toContain(d);
  });

  it('adds upgrade-insecure-requests only for https sites and lists analytics origins', () => {
    expect(metaCsp([], { upgradeInsecure: false })).not.toContain('upgrade-insecure-requests');
    expect(metaCsp([], { upgradeInsecure: false, connectSrc: ['https://stats.example'] })).toContain(
      "connect-src 'self' https://stats.example",
    );
  });

  it('lists the analytics origin in connect-src of both the meta and the header policy, only when configured', () => {
    const origin = ['https://stats.example.test'];
    expect(metaCsp([], { upgradeInsecure: false, connectSrc: origin })).toContain("connect-src 'self' https://stats.example.test;");
    expect(metaCsp([], { upgradeInsecure: false })).toContain("connect-src 'self';");
    expect(headerCsp({ connectSrc: origin })).toContain("connect-src 'self' https://stats.example.test;");
    expect(headerCsp()).toContain("connect-src 'self';");
    expect(headerCsp()).not.toMatch(/script-src|default-src/);
  });

  it('sends frame-ancestors in the header policy only', () => {
    const header = SECURITY_HEADERS.find(([k]) => k === 'Content-Security-Policy')?.[1] ?? '';
    expect(header).toContain("frame-ancestors 'none'");
    expect(header).not.toMatch(/script-src|default-src/);
  });
});

describe('inline script hashing', () => {
  it('hashes exactly the executable inline scripts', () => {
    const html = [
      '<script src="/a.js" async=""></script>',
      '<script>self.__next_f.push([1,"x"])</script>',
      '<script id="d" type="application/ld+json">{"a":1}</script>',
      '<script nonce="">  </script>',
      '<script>self.__next_f.push([1,"x"])</script>',
      '<script type="module">import("/x.js")</script>',
    ].join('');
    expect(inlineScriptHashes(html)).toEqual(
      [scriptHash('self.__next_f.push([1,"x"])'), scriptHash('import("/x.js")')].sort(),
    );
  });

  it('matches a known SHA-256 value', () => {
    expect(scriptHash('alert(1)')).toBe('sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI=');
  });
});

describe('meta CSP injection', () => {
  const page = '<!DOCTYPE html><html><head><meta charSet="utf-8"/><title>t</title><script>1</script></head><body></body></html>';

  it('places the policy right after the charset declaration and before any script', async () => {
    const out = injectMetaCsp(page, "default-src 'self'");
    await expect(out).toMatchFileSnapshot(golden('page-with-csp.html'));
    expect(out.indexOf('Content-Security-Policy')).toBeLessThan(out.indexOf('<script>'));
    expect(out.indexOf('charSet')).toBeLessThan(out.indexOf('Content-Security-Policy'));
  });

  it('is idempotent and replaces an older policy', () => {
    const once = injectMetaCsp(page, "default-src 'self'");
    expect(injectMetaCsp(once, "default-src 'self'")).toBe(once);
    expect(injectMetaCsp(once, "default-src 'none'").match(/Content-Security-Policy/g)).toHaveLength(1);
  });

  it('falls back to <head> and refuses pages without one', () => {
    expect(injectMetaCsp('<html><head></head></html>', 'x')).toContain('<head><meta http-equiv');
    expect(() => injectMetaCsp('<p>x</p>', 'x')).toThrow(/head/);
  });
});

describe('golden files per host format', () => {
  it('redirect stub', async () => {
    await expect(redirectStub({ to: '/docs/a/', canonical: 'https://example.org/docs/a/' })).toMatchFileSnapshot(golden('redirect-stub.html'));
  });
  it('cloudflare and netlify _headers', async () => {
    await expect(headersFile(fixture)).toMatchFileSnapshot(golden('headers.txt'));
  });
  it('_headers under a base path', async () => {
    await expect(headersFile(based)).toMatchFileSnapshot(golden('headers-base.txt'));
  });
  it('_redirects', async () => {
    await expect(redirectsFile(fixture)).toMatchFileSnapshot(golden('redirects.txt'));
  });
  it('vercel.json', async () => {
    await expect(vercelJson(fixture)).toMatchFileSnapshot(golden('vercel.json'));
    JSON.parse(vercelJson(fixture));
  });
  it('nginx include', async () => {
    await expect(nginxConf(fixture)).toMatchFileSnapshot(golden('nginx.conf'));
  });
  it('nginx include under a base path', async () => {
    await expect(nginxConf(based)).toMatchFileSnapshot(golden('nginx-base.conf'));
  });
  it('configured analytics: connect-src in every host format (golden)', async () => {
    await expect(headersFile(withAnalytics)).toMatchFileSnapshot(golden('headers-analytics.txt'));
    await expect(vercelJson(withAnalytics)).toMatchFileSnapshot(golden('vercel-analytics.json'));
    await expect(nginxConf(withAnalytics)).toMatchFileSnapshot(golden('nginx-analytics.conf'));
    await expect(nginxConf(withRaw)).toMatchFileSnapshot(golden('nginx-raw.conf'));
  });
  it('unconfigured analytics: connect-src is self only, in every host format', () => {
    for (const out of [headersFile(fixture), vercelJson(fixture), nginxConf(fixture)]) {
      expect(out).toContain("connect-src 'self';");
      expect(out).not.toContain('stats.example.test');
      expect(out).not.toContain('plausible');
    }
  });
  it('omits HSTS on http sites', () => {
    expect(headersFile({ ...fixture, siteUrl: 'http://127.0.0.1:8767' })).not.toContain('Strict-Transport-Security');
    expect(headersFile(fixture)).toContain('Strict-Transport-Security');
  });
});

describe('discovery headers', () => {
  it('every header-capable format points at llms.txt, with the base path', () => {
    for (const out of [headersFile(fixture), vercelJson(fixture), nginxConf(fixture)]) expect(out).toContain('</llms.txt>; rel=describedby');
    for (const out of [headersFile(based), vercelJson(based), nginxConf(based)]) expect(out).toContain('</seyal/llms.txt>; rel=describedby');
  });
  it('Markdown twins name their page as canonical (headers file and vercel; golden)', async () => {
    await expect(headersFile(withRaw)).toMatchFileSnapshot(golden('headers-raw.txt'));
    await expect(vercelJson(withRaw)).toMatchFileSnapshot(golden('vercel-raw.json'));
    expect(headersFile(withRaw)).toContain('Link: <https://example.org/docs/start/overview/>; rel=canonical');
  });
});

describe('content types of the discovery files and Markdown twins', () => {
  it('every header-capable format sets text/markdown and text/plain with a charset', () => {
    for (const out of [headersFile(withRaw), vercelJson(withRaw), nginxConf(withRaw)]) {
      expect(out).toMatch(/text\/markdown/);
    }
    for (const out of [headersFile(withRaw), vercelJson(withRaw)]) {
      expect(out).toContain('text/markdown; charset=utf-8');
      expect(out).toContain('text/plain; charset=utf-8');
      expect(out).toContain('application/xml; charset=utf-8');
      for (const f of ['/llms.txt', '/llms-full.txt', '/robots.txt', '/.well-known/security.txt', '/sitemap.xml']) expect(out).toContain(f);
    }
    const nginx = nginxConf(withRaw);
    expect(nginx).toContain('charset utf-8;');
    expect(nginx).toContain('charset_types text/plain text/markdown application/xml;');
    expect(nginx).toContain('location = /raw/start/overview.md {');
    expect(nginx).toContain('rel=canonical');
  });
});

describe('legacy docs redirects in every host format (golden)', () => {
  const real: EmitInput = { siteUrl: 'https://example.org', basePath: '/seyal', redirects: REDIRECTS };
  it('_redirects (cloudflare, netlify)', async () => {
    await expect(redirectsFile(real)).toMatchFileSnapshot(golden('redirects-legacy.txt'));
  });
  it('_redirects for Netlify forces every rule (301!) so it wins over the stub file; Cloudflare keeps the plain status', () => {
    const forced = redirectsFile(real, true).split('\n').filter((l) => l && !l.startsWith('#'));
    expect(forced.length).toBe(REDIRECTS.length);
    expect(forced.every((l) => / 30[12]!$/.test(l))).toBe(true);
    expect(redirectsFile(real)).not.toContain('!');
  });
  it('Netlify _redirects golden (301!)', async () => {
    await expect(redirectsFile(real, true)).toMatchFileSnapshot(golden('redirects-netlify-legacy.txt'));
  });
  it('vercel.json', async () => {
    await expect(vercelJson(real)).toMatchFileSnapshot(golden('vercel-legacy.json'));
  });
  it('nginx include', async () => {
    await expect(nginxConf(real)).toMatchFileSnapshot(golden('nginx-legacy.conf'));
  });
  it('has 40 redirects, each also written as a meta-refresh stub', () => {
    expect(REDIRECTS).toHaveLength(40);
    const root = mkdtempSync(join(tmpdir(), 'seyal-legacy-'));
    const outDir = join(root, 'out');
    mkdirSync(outDir, { recursive: true });
    writeFileSync(join(outDir, 'index.html'), '<html><head><meta charSet="utf-8"/></head></html>');
    emitSite({ ...real, outDir, deployDir: join(root, 'deploy'), hostTarget: 'generic' });
    for (const r of REDIRECTS) {
      const stub = readFileSync(join(outDir, r.from, 'index.html'), 'utf8');
      expect(stub).toContain(`content="0;url=/seyal${r.to}"`);
    }
  });
});

describe('emitSite', () => {
  function build(hostTarget: Parameters<typeof emitSite>[0]['hostTarget']) {
    const root = mkdtempSync(join(tmpdir(), 'seyal-emit-'));
    const outDir = join(root, 'out');
    mkdirSync(join(outDir, 'sub'), { recursive: true });
    writeFileSync(join(outDir, 'index.html'), '<html><head><meta charSet="utf-8"/><script>a()</script></head></html>');
    writeFileSync(join(outDir, 'sub', 'index.html'), '<html><head><meta charSet="utf-8"/><script>b()</script></head></html>');
    writeFileSync(join(outDir, 'data.txt'), 'untouched');
    const result = emitSite({ ...fixture, outDir, deployDir: join(root, 'deploy'), hostTarget });
    return { root, outDir, result };
  }

  it('gives every page its own script hashes and writes stubs (generic)', () => {
    const { outDir, result } = build('generic');
    expect(result).toEqual({ pages: 2, stubs: 2, files: [] });
    const a = readFileSync(join(outDir, 'index.html'), 'utf8');
    const b = readFileSync(join(outDir, 'sub', 'index.html'), 'utf8');
    expect(a).toContain(scriptHash('a()'));
    expect(a).not.toContain(scriptHash('b()'));
    expect(b).toContain(scriptHash('b()'));
    const stub = readFileSync(join(outDir, 'start', 'overview', 'index.html'), 'utf8');
    expect(stub).toContain('http-equiv="refresh" content="0;url=/docs/start/overview/"');
    expect(stub).toContain('rel="canonical" href="https://example.org/docs/start/overview/"');
    // One inline script keeps the #fragment; its hash is the only script source in the stub's own policy.
    expect(stub.match(/<script/g)).toHaveLength(1);
    expect(stub).toContain(`script-src '${scriptHash(stubScript('/docs/start/overview/'))}'`);
    expect(stub).toContain('location.replace("/docs/start/overview/"+location.hash)');
    expect(readFileSync(join(outDir, 'data.txt'), 'utf8')).toBe('untouched');
  });

  it('puts the analytics origin into every page\'s meta policy only when configured', () => {
    const root = mkdtempSync(join(tmpdir(), 'seyal-emit-'));
    for (const [name, connectSrc] of [['on', ['https://stats.example.test']], ['off', []]] as const) {
      const outDir = join(root, name);
      mkdirSync(outDir, { recursive: true });
      writeFileSync(join(outDir, 'index.html'), '<html><head><meta charSet="utf-8"/></head></html>');
      emitSite({ ...fixture, redirects: [], connectSrc, outDir, deployDir: join(root, 'deploy'), hostTarget: 'generic' });
      const html = readFileSync(join(outDir, 'index.html'), 'utf8');
      expect(html.includes("connect-src 'self' https://stats.example.test;")).toBe(name === 'on');
      expect(html).toContain("connect-src 'self'");
    }
  });

  it.each([
    ['github-pages', [], []],
    ['cloudflare', ['_headers', '_redirects'], ['_headers', '_redirects']],
    ['netlify', ['_headers', '_redirects'], ['_headers', '_redirects']],
    ['vercel', ['deploy/vercel.json'], []],
    ['nginx', ['deploy/nginx.conf'], []],
  ] as const)('%s writes only its own host files', (target, files, inOut) => {
    const { outDir, root, result } = build(target);
    expect(result.files).toEqual(files);
    for (const f of inOut) expect(existsSync(join(outDir, f))).toBe(true);
    if (target === 'vercel') expect(existsSync(join(root, 'deploy', 'vercel.json'))).toBe(true);
    if (target === 'nginx') expect(existsSync(join(root, 'deploy', 'nginx.conf'))).toBe(true);
    if (target === 'github-pages' || target === 'vercel' || target === 'nginx') expect(existsSync(join(outDir, '_headers'))).toBe(false);
  });
});

describe('duplicate not-found exports', () => {
  it('removes /404/ and /_not-found/ so only 404.html answers unknown paths', () => {
    const root = mkdtempSync(join(tmpdir(), 'seyal-404-'));
    const outDir = join(root, 'out');
    for (const d of ['404', '_not-found']) {
      mkdirSync(join(outDir, d), { recursive: true });
      writeFileSync(join(outDir, d, 'index.html'), '<html><head></head></html>');
    }
    writeFileSync(join(outDir, '404.html'), '<html><head></head></html>');
    emitSite({ ...fixture, redirects: [], outDir, deployDir: join(root, 'deploy'), hostTarget: 'generic' });
    expect(existsSync(join(outDir, '404.html'))).toBe(true);
    expect(existsSync(join(outDir, '404'))).toBe(false);
    expect(existsSync(join(outDir, '_not-found'))).toBe(false);
  });
});

describe('policy data', () => {
  it('has redirects that are well-formed site paths', () => {
    for (const r of REDIRECTS) {
      expect(r.from).toMatch(/^\/.*\/$/);
      expect(r.to).toMatch(/^\/.*\/$/);
      expect(r.from).not.toBe(r.to);
    }
  });
});
