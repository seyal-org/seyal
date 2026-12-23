import starlight from '@astrojs/starlight';
import { defineConfig } from 'astro/config';
import { baseLinks } from './src/plugins/base-links.mjs';

// The site is served by GitHub Pages as a project site: https://seyal-org.github.io/seyal/
const site = 'https://seyal-org.github.io';
const base = '/seyal';

export default defineConfig({
  site,
  base,
  integrations: [
    starlight({
      title: 'Seyal Docs',
      favicon: '/favicon.png',
      customCss: ['./src/styles/docs.css'],
      description: 'Install, use, and automate the Seyal terminal and execution workspace.',
      social: [{ icon: 'github', label: 'GitHub', href: 'https://github.com/seyal-org/seyal' }],
      sidebar: [
        { label: 'Home', link: '/' },
        {
          label: 'Start here',
          items: ['start/overview', 'start/install', 'start/quick-start', 'start/concepts', 'start/choices-and-limits', 'start/keyboard'],
        },
        {
          label: 'Use Seyal',
          items: [
            'terminal/workflows',
            'terminal/layout',
            'terminal/test-in-a-worktree',
            'terminal/git-review',
            'terminal/tasks',
            'terminal/notifications',
            'terminal/menu-bar',
            'terminal/session-state',
            'terminal/connecting-machines',
            'terminal/browser',
          ],
        },
        {
          label: 'Agents',
          items: ['agents', 'agents/coordination', 'agents/side-by-side', 'agents/automation', 'agents/integrations', 'agents/agent-profiles', 'agents/configuration', 'agents/agent-guide'],
        },
        {
          label: 'Configure',
          items: ['configure/customize', 'configure/configuration', 'configure/config-reference', 'configure/security', 'configure/packs', 'configure/plugins', 'configure/marketplace'],
        },
        {
          label: 'Reference',
          items: ['reference/cli', 'reference/socket-api', 'reference/mcp', 'reference/headless', 'reference/jobs', 'reference/network-and-data', 'reference/compatibility'],
        },
        { label: 'Build for Seyal', items: ['build/agent-reporting'] },
        {
          label: 'Help',
          items: ['help/troubleshooting', 'help/release-status', 'help/platforms', 'help/updates', 'help/support'],
        },
      ],
    }),
    baseLinks({ base }),
  ],
});
