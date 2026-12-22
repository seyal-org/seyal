// Shared by the three Playwright configs (default e2e, cross-browser smoke, visual). One fresh server on one port per run,
// chosen here and inherited by workers through the environment. Set E2E_PORT to pin it. reuseExistingServer is always off:
// a stale server could serve an old build.
if (!process.env.E2E_PORT) process.env.E2E_PORT = String(20000 + Math.floor(Math.random() * 30000));
export const port = Number(process.env.E2E_PORT);
export const baseURL = `http://127.0.0.1:${port}`;
export const singleServer = [
  {
    command: 'node scripts/preview.mjs',
    env: { PORT: String(port), OUT_DIR: 'out' },
    url: `http://127.0.0.1:${port}/`,
    reuseExistingServer: false,
  },
];
