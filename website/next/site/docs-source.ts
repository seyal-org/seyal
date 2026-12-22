// Where the docs sources live and which release they describe. Slice 6 replaces DOCS_RELEASE with the value
// parsed from help/release-status.md (see release-pin.ts); until then it is the release the docs say
// "Not in release ..." about, and a test checks it against that page. Paths are relative to the package root
// (the working directory of `next build` and of the tests).
import { join } from 'node:path';

export const DOCS_ROOT = join(/* turbopackIgnore: true */ process.cwd(), '..', 'src', 'content', 'docs');
export const DOCS_RELEASE = '2026.12.16';
