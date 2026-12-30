// Blog loader: website/src/content/blog/YYYY-MM-DD-slug.md. Drafts never leave this module unless the
// caller asks for them (tests), so they cannot reach pages, the sitemap or feeds. Node only.
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { z } from 'zod';
import { BLOG_FILE, blogFrontmatter, type BlogFrontmatter } from './blog-schema.ts';
import { BLOG_ENABLED } from './flags.ts';
import { splitFrontmatter } from './frontmatter.ts';
import { blogDir, lastCommitDate, repoRoot } from './repo.ts';

export type BlogPost = BlogFrontmatter & { readonly slug: string; readonly body: string; readonly file: string };

export function loadBlog(root: string = blogDir(), opts: { drafts?: boolean; repo?: string } = {}): BlogPost[] {
  if (!existsSync(root)) return [];
  const repo = opts.repo ?? repoRoot();
  const posts = readdirSync(root).filter((n) => n.endsWith('.md')).sort().map((name) => {
    const m = BLOG_FILE.exec(name);
    if (!m) throw new Error(`${name}: blog files are named YYYY-MM-DD-slug.md (lower case, hyphens)`);
    const file = join(root, name);
    const { data, body } = splitFrontmatter(readFileSync(file, 'utf8'), name);
    const parsed = blogFrontmatter.safeParse(data);
    if (!parsed.success) throw new Error(`${name}: invalid frontmatter\n${z.prettifyError(parsed.error)}`);
    const fm = parsed.data;
    if (fm.date !== m[1]) throw new Error(`${name}: frontmatter date ${fm.date} differs from the date in the file name`);
    if (fm.updated !== undefined && fm.updated < fm.date) throw new Error(`${name}: updated is before date`);
    for (const s of fm.sources) if (!existsSync(join(repo, s))) throw new Error(`${name}: source ${s} does not exist in the repository`);
    return { ...fm, slug: m[2] ?? '', body: body.trim(), file };
  });
  const slugs = posts.map((p) => p.slug);
  const dup = slugs.find((s, i) => slugs.indexOf(s) !== i);
  if (dup) throw new Error(`two blog posts share the slug ${dup}`);
  return posts.filter((p) => opts.drafts === true || !p.draft).sort((a, b) => (a.date === b.date ? a.slug.localeCompare(b.slug) : b.date.localeCompare(a.date)));
}

let cache: BlogPost[] | undefined;
/** The published posts; none while BLOG_ENABLED is off (site/flags.ts), so nothing downstream sees the post. */
export const blogPosts = (): BlogPost[] => (BLOG_ENABLED ? (cache ??= loadBlog()) : []);

/** Last git change of the post, or its own date outside a checkout; used for `updated` in feeds. */
export function postUpdated(p: BlogPost): string {
  if (p.updated) return p.updated;
  const commit = lastCommitDate(p.file)?.slice(0, 10) ?? p.date;
  return commit > p.date ? commit : p.date; // a post can be committed before the day it is dated
}
