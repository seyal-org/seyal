// Build-time feature switches. One typed switch per switchable surface; defaults are the launch state.
//
// BLOG_ENABLED (default off): the blog is out of the launch. Off, the build has no /blog/ routes and no feeds (the route files are
// named page.blog.tsx / route.blog.ts and next.config.ts adds those extensions only when the switch is on), the post is not rendered,
// and Blog is absent from the title bar, footer, palette, sitemap, llms.txt, JSON-LD, feed alternates and checks. The blog code, the
// post (website/src/content/blog) and their tests stay in the repository: `BLOG_ENABLED=1 npm test`, `BLOG_ENABLED=1 npm run build`.
// Accepts 1 or true. Client code reads NEXT_PUBLIC_BLOG_ENABLED, which next.config.ts sets from BLOG_ENABLED.

const on = (v: string | undefined): boolean => v === '1' || v === 'true';

export const BLOG_ENABLED: boolean = on(process.env.NEXT_PUBLIC_BLOG_ENABLED) || on(process.env.BLOG_ENABLED);
