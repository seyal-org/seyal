// Where the docs sources live and which release they describe. DOCS_RELEASE is the release the docs say
// "Not in release ..." about; a test checks it against help/release-status.md. The footer's build and the claims'
// release pin come from site/releases.ts. Paths are relative to the package root
// (the working directory of `next build` and of the tests).
import { join } from 'node:path';

export const DOCS_ROOT = join(/* turbopackIgnore: true */ process.cwd(), '..', 'src', 'content', 'docs');
export const DOCS_RELEASE = '2026.12.16';
