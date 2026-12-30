// Build-time feature switches. One typed switch per switchable surface; defaults are the public state.
//
// BLOG_ENABLED (default on). `BLOG_ENABLED=0` builds the site without the blog: no /blog/ routes and no feeds (the route files are
// named page.blog.tsx / route.blog.ts and next.config.ts adds those extensions only when the switch is on), the posts are not
// rendered, and Blog is absent from the title bar, footer, palette, sitemap, llms.txt, JSON-LD, feed alternates and checks.
// Client code reads NEXT_PUBLIC_BLOG_ENABLED, which next.config.ts sets from BLOG_ENABLED.

const value: string | undefined = process.env.NEXT_PUBLIC_BLOG_ENABLED || process.env.BLOG_ENABLED;

export const BLOG_ENABLED: boolean = value !== '0' && value !== 'false';
