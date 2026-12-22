import { loadEnv } from '@/lib/env';
import { blogPosts, postUpdated } from '@site/blog-content.ts';
import { atomFeed } from '@site/feed.ts';

export const dynamic = 'force-static';

export function GET(): Response {
  const env = loadEnv();
  return new Response(atomFeed({ siteUrl: env.siteUrl, basePath: env.basePath, posts: blogPosts(), updatedOf: postUpdated }), {
    headers: { 'Content-Type': 'application/atom+xml; charset=utf-8' },
  });
}
