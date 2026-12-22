// Locations of the repository content the site reads. Node only (build scripts and Server Components).
import { execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { dirname, join } from 'node:path';

/** website/next today; website/ after the cutover. Builds, tests and scripts all run from this directory. */
export const APP_ROOT = process.cwd();

/**
 * The repository root: SEYAL_REPO_ROOT when set (a source tarball without .git), else the first ancestor holding a
 * `.git` entry (a file in linked worktrees). Outside both the build fails: docs, blog sources and `sources` paths
 * all live in the repository. Without git history only the "last updated" dates are left out.
 */
export function repoRoot(): string {
  const forced = process.env.SEYAL_REPO_ROOT;
  if (forced) return forced;
  let dir = APP_ROOT;
  for (;;) {
    if (existsSync(join(dir, '.git'))) return dir;
    const up = dirname(dir);
    if (up === dir) throw new Error('not inside a git checkout: run from website/next in the repository, or set SEYAL_REPO_ROOT to the repository root');
    dir = up;
  }
}

/** Docs source: the only copy of the docs. Never duplicated into this app. */
export const docsDir = (): string => join(repoRoot(), 'website', 'src', 'content', 'docs');
export const blogDir = (): string => join(repoRoot(), 'website', 'src', 'content', 'blog');
export const publicDir = (): string => join(repoRoot(), 'website', 'public');

/** Repository-relative path with forward slashes, for GitHub URLs and `sources`. */
export const repoRelative = (abs: string): string => abs.slice(repoRoot().length + 1).split('\\').join('/');

/** Commit date (ISO 8601) of the last change to a file, or undefined outside a git checkout. */
export function lastCommitDate(abs: string): string | undefined {
  try {
    const out = execFileSync('git', ['log', '-1', '--format=%cI', '--', abs], { cwd: repoRoot(), encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
    return out === '' ? undefined : out;
  } catch {
    return undefined;
  }
}
