// Build-time rules for site/claims.ts (Node only: reads the docs). Used by the home page at build and by tests.
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import type { Claim, Surface } from './claims.ts';

export type ClaimsContext = {
  /** Directory with the docs sources (website/src/content/docs). */
  readonly docsRoot: string;
  /** Tag of the public release the site is pinned to, or null while there is none. */
  readonly pinTag: string | null;
  /** Release the docs mark with "Not in release X", for example 0.0.1-beta.6. */
  readonly docsRelease: string;
};

/** GitHub-style heading slug, which is what the docs renderer uses for anchors. */
export function slug(heading: string): string {
  return heading
    .toLowerCase()
    .replace(/[`*_[\]()]/g, '')
    .replace(/[^\p{L}\p{N} -]/gu, '')
    .trim()
    .replace(/ +/g, '-');
}

/** The text of the section that starts at `anchor` (to the next heading of equal or higher level), or the whole file. */
export function sectionOf(markdown: string, anchor: string | undefined): string | null {
  if (!anchor) return markdown;
  const lines = markdown.split('\n');
  const start = lines.findIndex((l) => /^#{1,6} /.test(l) && slug(l.replace(/^#+ /, '')) === anchor);
  if (start < 0) return null;
  const level = (lines[start] as string).match(/^#+/)![0].length;
  let end = lines.length;
  for (let i = start + 1; i < lines.length; i++) {
    const m = (lines[i] as string).match(/^(#{1,6}) /);
    if (m && (m[1] as string).length <= level) {
      end = i;
      break;
    }
  }
  return lines.slice(start, end).join('\n');
}

export function checkClaims(claims: readonly Claim[], ctx: ClaimsContext): string[] {
  const errors: string[] = [];
  for (const c of claims) {
    const [file, anchor] = c.source.split('#') as [string, string | undefined];
    const path = join(ctx.docsRoot, file);
    let section: string | null = null;
    if (!existsSync(path)) errors.push(`${c.id}: source ${file} does not exist`);
    else {
      section = sectionOf(readFileSync(path, 'utf8'), anchor);
      if (section === null) errors.push(`${c.id}: anchor #${anchor} not found in ${file}`);
    }
    if (c.status === 'shipped') {
      if (!c.since) errors.push(`${c.id}: a shipped claim needs since`);
      else if (c.since !== ctx.pinTag)
        errors.push(`${c.id}: shipped since ${c.since} but the release pin is ${ctx.pinTag ?? 'none'}`);
    } else if (c.since) errors.push(`${c.id}: since is only for shipped claims`);
    if (c.status === 'experimental' && (!c.tested || !c.notTested)) {
      errors.push(`${c.id}: an experimental claim needs both tested and notTested`);
    }
    if (c.status === 'development' && section !== null && !section.includes(`Not in release ${ctx.docsRelease}`)) {
      errors.push(`${c.id}: a development-build claim's source section must say "Not in release ${ctx.docsRelease}"`);
    }
  }
  return errors;
}

/** Surfaces where a `planned` claim may be shown. */
const PLANNED_SURFACES: readonly Surface[] = ['release-status', 'changelog'];

export function checkUse(claims: readonly Claim[], used: readonly { id: string; surface: Surface }[]): string[] {
  const errors: string[] = [];
  for (const u of used) {
    const c = claims.find((x) => x.id === u.id);
    if (!c) errors.push(`${u.id}: used on ${u.surface} but not in the registry`);
    else if (c.status === 'planned' && !PLANNED_SURFACES.includes(u.surface)) {
      errors.push(`${u.id}: a planned claim cannot be shown on ${u.surface}`);
    }
  }
  return errors;
}

export function assertClaims(
  claims: readonly Claim[],
  ctx: ClaimsContext,
  used: readonly { id: string; surface: Surface }[],
): void {
  const errors = [...checkClaims(claims, ctx), ...checkUse(claims, used)];
  if (errors.length) throw new Error(`Claims registry violations:\n- ${errors.join('\n- ')}`);
}
