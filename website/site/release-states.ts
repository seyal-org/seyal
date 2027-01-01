import { z } from 'zod';
import { RELEASE_STATES, TAG_PATTERN, type ReleaseState } from './releases-schema.ts';

// Historical release states and optional checked release notes available to offline builds.
// Git cannot establish publication. Deployment builds supplement this table with GitHub Releases data.
// Regular CI requires known historical date tags here and every listed tag in Git.
//
// Checked 2026-12-30 against the GitHub release pages: v0.0.1-beta.1 through v0.0.1-beta.6 are
// published prereleases. Checked 2027-01-01: v1.0.0 is the published stable release, built from the
// v0.0.1-beta.6 commit. The older v2026.12.21 and v2026.12.22 releases remain drafts.
// v2026.12.16 was withdrawn; its tag, with v2026.12.15, is no longer on GitHub, so neither
// appears here.
// Offline builds use the checked states below. Release deployments also read GitHub's
// published-release snapshot so a newly published tag can be shown without a docs commit.
// The schema refuses a public state without evidence, and public notes without a public state.

const REPO_RELEASES = 'https://github.com/seyal-org/seyal/releases/tag/';

export const stateEntrySchema = z
  .strictObject({
    state: z.enum(RELEASE_STATES),
    evidence: z.strictObject({ url: z.url(), checked: z.string().regex(/^\d{4}-\d{2}-\d{2}$/) }).optional(),
    /** User-facing lines copied from the PUBLISHED release. Never for drafts (draft notes are not public). */
    notes: z.array(z.string().min(1).max(280)).max(8).optional(),
  })
  .refine((e) => (e.state !== 'beta' && e.state !== 'stable') || e.evidence !== undefined, {
    message: 'a public state needs evidence {url, checked}',
    path: ['evidence'],
  })
  .refine((e) => e.notes === undefined || e.state === 'beta' || e.state === 'stable', {
    message: 'only public releases may carry notes',
    path: ['notes'],
  });

export type StateEntry = z.infer<typeof stateEntrySchema>;
export type StateTable = Readonly<Record<string, StateEntry>>;

/** Validates a state table; a public entry must cite the release page of its own tag. */
export function parseStateTable(raw: unknown): StateTable {
  const table = z.record(z.string().regex(TAG_PATTERN), stateEntrySchema).parse(raw);
  for (const [tag, e] of Object.entries(table)) {
    if (e.evidence && e.evidence.url !== `${REPO_RELEASES}${tag}`) {
      throw new Error(`${tag}: evidence url must be ${REPO_RELEASES}${tag}`);
    }
  }
  return table;
}

const s = (state: ReleaseState): StateEntry => ({ state });

export const RELEASE_TABLE: StateTable = parseStateTable({
  'v2026.12.17': s('tag-only'),
  'v2026.12.21': s('draft'),
  'v2026.12.22': s('draft'),
  'v0.0.1-beta.1': {
    state: 'beta',
    evidence: { url: `${REPO_RELEASES}v0.0.1-beta.1`, checked: '2026-12-26' },
  },
  'v0.0.1-beta.2': {
    state: 'beta',
    evidence: { url: `${REPO_RELEASES}v0.0.1-beta.2`, checked: '2026-12-26' },
  },
  'v0.0.1-beta.3': {
    state: 'beta',
    evidence: { url: `${REPO_RELEASES}v0.0.1-beta.3`, checked: '2026-12-26' },
  },
  'v0.0.1-beta.4': {
    state: 'beta',
    evidence: { url: `${REPO_RELEASES}v0.0.1-beta.4`, checked: '2026-12-30' },
  },
  'v0.0.1-beta.5': {
    state: 'beta',
    evidence: { url: `${REPO_RELEASES}v0.0.1-beta.5`, checked: '2026-12-30' },
  },
  'v0.0.1-beta.6': {
    state: 'beta',
    evidence: { url: `${REPO_RELEASES}v0.0.1-beta.6`, checked: '2026-12-30' },
    // Shortened from the published notes (merged pull requests), user-visible changes only.
    notes: [
      'Quick Connect and the Connections view replace the connections popover.',
      'Local agent orchestration: isolated workers, task dependencies, guarded approvals, verification and run history.',
      'Copilot and Gemini terminals are recognised as ready to receive work.',
      'Failed agents have their own group in the inbox.',
      'Urgent macOS notifications arrive while the window is closed.',
      'Markdown file and web links in agent output can be followed.',
      'seyal --help and seyal --version answer without opening a window.',
      'Beta installs as Seyal Beta with its own service, settings and layout.',
    ],
  },
  'v1.0.0': {
    state: 'stable',
    evidence: { url: `${REPO_RELEASES}v1.0.0`, checked: '2027-01-01' },
    notes: [
      'The first stable release, signed and notarized for Apple Silicon Macs.',
      'Built from the same commit as v0.0.1-beta.6, so it has the same features.',
      'Installs as Seyal with the command seyal, and can sit beside Seyal Beta.',
    ],
  },
});
