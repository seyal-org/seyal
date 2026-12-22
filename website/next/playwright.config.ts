import { defineConfig } from '@playwright/test';

// Serves the exported out/ (build first: SITE_URL=http://127.0.0.1:8768 npm run build).
// PW_CHANNEL=chrome uses an installed Chrome instead of the Playwright download.
const port = Number(process.env.E2E_PORT ?? 8768);
const channel = process.env.PW_CHANNEL;

export default defineConfig({
  testDir: 'e2e',
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  reporter: process.env.CI ? [['list'], ['html', { open: 'never' }]] : [['list']],
  use: {
    trace: 'retain-on-failure',
    baseURL: `http://127.0.0.1:${port}`,
    ...(channel ? { channel } : {}),
    // Headless Chromium has no GPU: WebGL2 comes from SwiftShader (software). Real-GPU checks are manual.
    launchOptions: { args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--ignore-gpu-blocklist'] },
  },
  webServer: {
    command: 'node scripts/preview.mjs',
    env: { PORT: String(port) },
    url: `http://127.0.0.1:${port}/`,
    // E2E_NO_REUSE=1 always starts a fresh server (parallel agents use their own ports).
    reuseExistingServer: !process.env.CI && !process.env.E2E_NO_REUSE,
  },
});
