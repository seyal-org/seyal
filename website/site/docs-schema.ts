// Frontmatter of docs pages (website/src/content/docs/**/*.md). Strict: an unknown key fails the build.
import { z } from 'zod';

export const docsFrontmatter = z.strictObject({
  title: z.string().min(1).max(70),
  description: z.string().min(50).max(170),
});

export type DocsFrontmatter = z.infer<typeof docsFrontmatter>;
