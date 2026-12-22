import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { blogPosts } from '../site/blog-content.ts';
import { BLOG_ENABLED } from '../site/flags.ts';
import { docsPages } from '../site/docs-content.ts';
import { PENDING_ROUTES } from '../site/pending-routes.ts';

const appDir = join(process.cwd(), 'src', 'app');

/** True when an internal route (with trailing slash) is a built page: an app route, a docs page or a blog post. */
export function routeBuilt(route: string): boolean {
  const parts = route.split('/').filter(Boolean);
  if (existsSync(join(appDir, ...parts, 'page.tsx'))) return true;
  if (BLOG_ENABLED && existsSync(join(appDir, ...parts, 'page.blog.tsx'))) return true; // route files of the blog (site/flags.ts)
  if (parts[0] === 'docs') {
    const slug = parts.slice(1).join('/');
    return docsPages().some((p) => (p.slug === '' || p.slug === 'index' ? slug === '' : p.slug === slug));
  }
  if (parts[0] === 'blog' && parts.length === 2) return blogPosts().some((p) => p.slug === parts[1]);
  return false;
}

/** Built, or listed in site/pending-routes.ts (empty now). */
export const isKnownRoute = (route: string): boolean => routeBuilt(route) || PENDING_ROUTES.some((p) => route.startsWith(p.prefix));
