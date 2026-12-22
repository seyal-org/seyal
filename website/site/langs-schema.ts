// Validation for site/langs.ts. Used by the server-rendered hero and by the unit tests; it is not imported
// by the client chunk, so zod stays out of the browser.
import { z } from 'zod';
import type { LangEntry } from './langs.ts';

/** Structural BCP-47 check (language, optional script and region); Intl validates the tag as well. */
const BCP47 = /^[a-z]{2,3}(-[A-Z][a-z]{3})?(-([A-Z]{2}|\d{3}))?$/;

const entry = z.strictObject({
  code: z.string().regex(/^[a-z]{2,3}(-[A-Za-z]{4})?$/),
  language: z.string().min(1),
  script: z.string().min(1),
  text: z.string().min(1),
  lang: z.string().regex(BCP47),
  reviewed: z.boolean(),
  origin: z.literal(true).optional(),
});

export const langsSchema = z
  .array(entry)
  .min(1)
  .superRefine((list, ctx) => {
    const seen = new Set<string>();
    list.forEach((e, i) => {
      if (seen.has(e.code)) ctx.addIssue({ code: 'custom', message: `duplicate code ${e.code}`, path: [i, 'code'] });
      seen.add(e.code);
      let ok = false;
      try {
        ok = Intl.getCanonicalLocales(e.lang).length === 1;
      } catch {
        ok = false;
      }
      if (!ok) ctx.addIssue({ code: 'custom', message: `invalid language tag ${e.lang}`, path: [i, 'lang'] });
    });
    if (list.filter((e) => e.origin).length !== 1) ctx.addIssue({ code: 'custom', message: 'exactly one origin entry (Tamil)' });
  });

/** Throws with a readable message when the data is malformed. Runs at build time in the Home page. */
export function parseLangs(list: readonly LangEntry[]): readonly LangEntry[] {
  return langsSchema.parse(list) as readonly LangEntry[];
}

/** Scripts written right to left. Used for `dir` in the name list. */
export const RTL_SCRIPTS: ReadonlySet<string> = new Set(['Arabic', 'Hebrew', 'Syriac', 'Thaana', 'N\u2019Ko']);
