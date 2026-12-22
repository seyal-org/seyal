// Builds the two analytics variants the e2e suite needs next to the default `out/`:
//   out-console    ANALYTICS_PROVIDER=console (events printed to the browser console, web vitals sample 1)
//   out-plausible  ANALYTICS_PROVIDER=plausible with a mock endpoint (the e2e test answers it; nothing real is contacted)
// Each build replaces out/, so run the default build last (make site-next-check does).
import { execFileSync } from 'node:child_process';
import { cpSync, rmSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const base = { ...process.env, NEXT_TELEMETRY_DISABLED: '1', SITE_URL: process.env.SITE_URL ?? 'http://127.0.0.1:8768' };
const variants = {
  'out-console': { ANALYTICS_PROVIDER: 'console', ANALYTICS_WEB_VITALS_SAMPLE: '1' },
  'out-plausible': {
    ANALYTICS_PROVIDER: 'plausible',
    ANALYTICS_DOMAIN: 'example.org',
    ANALYTICS_ENDPOINT: 'https://stats.example.test/api/event',
    ANALYTICS_WEB_VITALS_SAMPLE: '0',
  },
};
for (const [dir, env] of Object.entries(variants)) {
  execFileSync('npm', ['run', 'build'], { cwd: root, env: { ...base, ...env }, stdio: 'inherit' });
  rmSync(join(root, dir), { recursive: true, force: true });
  cpSync(join(root, 'out'), join(root, dir), { recursive: true });
}
console.log(`variants written: ${Object.keys(variants).join(', ')}`);
