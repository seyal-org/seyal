// Frontmatter of blog posts (website/src/content/blog/YYYY-MM-DD-slug.md). Strict.
import { z } from 'zod';

export const BLOG_TAGS = ['guides', 'engineering', 'release-notes', 'design', 'security'] as const;

const isoDate = z.iso.date();

export const blogFrontmatter = z.strictObject({
  title: z.string().min(1).max(90),
  description: z.string().min(50).max(170),
  date: isoDate,
  updated: isoDate.optional(),
  author: z.string().min(1),
  /** The repository commit the post was checked against. For maintainers; not shown on the page. */
  checked_at: z.string().regex(/^[0-9a-f]{7,40}$/, 'a git commit hash'),
  tags: z.array(z.enum(BLOG_TAGS)).min(1),
  /** Repository paths the post is based on. Each must exist. For maintainers; not shown on the page. */
  sources: z.array(z.string().regex(/^[A-Za-z0-9._/-]+$/, 'a repository path without spaces or ..').refine((p) => !p.split('/').includes('..'), 'no .. segments')).min(1),
  draft: z.boolean(),
});

export type BlogFrontmatter = z.infer<typeof blogFrontmatter>;

export const BLOG_FILE = /^(\d{4}-\d{2}-\d{2})-([a-z0-9]+(?:-[a-z0-9]+)*)\.md$/;
