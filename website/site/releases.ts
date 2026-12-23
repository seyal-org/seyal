import generated from './generated/releases.json';
import { deriveDownloadState, describeBuild, parseReleases } from './releases-schema.ts';

// The release data of this build (written by `npm run releases`, which every npm script runs first).
// Parsed once, so a malformed file stops the build instead of reaching a page.
export const RELEASES = parseReleases(generated);
export const DOWNLOAD_STATE = deriveDownloadState(RELEASES.releases);
export const BUILD = describeBuild(RELEASES);
