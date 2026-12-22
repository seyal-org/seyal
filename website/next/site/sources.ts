import { REPO_URL } from './nav.ts';

// Every factual line on the information pages names a repository path. Paths are checked against the
// checkout by tests/sources.test.ts, so a renamed or deleted doc fails the build instead of the reader.

export const DOCS_ROOT = 'website/src/content/docs/';

/** Link target for a repository path (the default branch on GitHub; the docs routes arrive in a later slice). */
export function sourceUrl(path: string): string {
  return `${REPO_URL}/blob/main/${path}`;
}

/** Short label: docs pages show their path inside the docs tree, other files show the repository path. */
export function sourceLabel(path: string): string {
  return path.startsWith(DOCS_ROOT) ? path.slice(DOCS_ROOT.length) : path;
}

export const doc = (rel: string): string => `${DOCS_ROOT}${rel}`;
