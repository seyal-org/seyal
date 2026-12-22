import { defineConfig } from '@playwright/test';

// Serves the exported out/ (build first: SITE_URL=http://127.0.0.1:8768 npm run build).
// PW_CHANNEL=chrome uses an installed Chrome instead of the Playwright download.
// One port per run, chosen in the runner and inherited by its workers through the environment, so two runs in one
// checkout cannot reach each other's server. Set E2E_PORT to pin it.
// The console variant is served on port + 1, the plausible variant on port + 2.
if (!process.env.E2E_PORT) process.env.E2E_PORT = String(20000 + Math.floor(Math.random() * 30000));
const port = Number(process.env.E2E_PORT);
const channel = process.env.PW_CHANNEL;

export default defineConfig({
  testDir: 'e2e',
  // Heavy suites have their own configs (npm run e2e:browsers, npm run e2e:visual).
  testIgnore: ['**/browsers/**', '**/visual/**'],
  // Software WebGL (SwiftShader) makes the hero heavy when several workers run at once: generous, explicit timeouts.
  timeout: 60_000,
  expect: { timeout: 15_000 },
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  // No retries, and a test that passes only on a retry would fail the run anyway: flakes are bugs.
  retries: 0,
  failOnFlakyTests: true,
  reporter: process.env.CI ? [['list'], ['html', { open: 'never' }]] : [['list']],
  use: {
    trace: 'retain-on-failure',
    baseURL: `http://127.0.0.1:${port}`,
    ...(channel ? { channel } : {}),
    // Headless Chromium has no GPU: WebGL2 comes from SwiftShader (software). Real-GPU checks are manual.
    launchOptions: { args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--ignore-gpu-blocklist'] },
  },
  // Three servers: the default build (analytics off) and the two analytics variants from `npm run e2e:variants`.
  // Always started fresh: a stale server could serve an old build.
  webServer: [
    { dir: 'out', port },
    { dir: 'out-console', port: port + 1 },
    { dir: 'out-plausible', port: port + 2 },
  ].map(({ dir, port: p }) => ({
    command: 'node scripts/preview.mjs',
    env: { PORT: String(p), OUT_DIR: dir },
    url: `http://127.0.0.1:${p}/`,
    reuseExistingServer: false,
  })),
});
