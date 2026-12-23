import { defineConfig, devices } from '@playwright/test';
import { baseURL, singleServer } from './playwright.shared';

// Cross-browser smoke: WebKit (Safari's engine) and Firefox against the default build in out/. `npm run e2e:browsers`.
// Browsers: npx playwright install webkit firefox. Playwright's WebKit is not Safari itself: manual Safari checks stay on the launch list.
export default defineConfig({
  testDir: 'e2e/browsers',
  timeout: 90_000,
  expect: { timeout: 20_000 },
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: 0,
  failOnFlakyTests: true,
  reporter: process.env.CI ? [['list'], ['html', { open: 'never', outputFolder: 'playwright-report-browsers' }]] : [['list']],
  outputDir: 'test-results-browsers',
  use: { baseURL, trace: 'retain-on-failure' },
  projects: [
    { name: 'webkit', use: { ...devices['Desktop Safari'] } },
    { name: 'firefox', use: { ...devices['Desktop Firefox'] } },
  ],
  webServer: singleServer,
});
