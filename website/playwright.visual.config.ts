import { defineConfig, devices } from '@playwright/test';
import { baseURL, singleServer } from './playwright.shared';

// Visual regression: Chromium only, committed baselines under e2e/visual/__screenshots__ (see README, "Visual regression").
// Baselines are only valid when generated and compared inside the pinned Playwright container (`npm run e2e:visual:docker`):
// font rasterisation and anti-aliasing differ per OS. A run on another OS fails by design unless E2E_VISUAL_ANY_OS=1.
export default defineConfig({
  testDir: 'e2e/visual',
  timeout: 90_000,
  expect: { timeout: 20_000, toHaveScreenshot: { timeout: 60_000, maxDiffPixelRatio: 0.002, animations: 'disabled', caret: 'hide' } },
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: 0,
  reporter: process.env.CI ? [['list'], ['html', { open: 'never', outputFolder: 'playwright-report-visual' }]] : [['list']],
  outputDir: 'test-results-visual',
  snapshotPathTemplate: '{testDir}/__screenshots__/{testFilePath}/{arg}{ext}',
  use: { baseURL, ...devices['Desktop Chrome'], trace: 'retain-on-failure' },
  webServer: singleServer,
});
