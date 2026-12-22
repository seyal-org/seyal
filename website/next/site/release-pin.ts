import { z } from 'zod';

// The build every page describes ("Describes build: <tag>" in the footer). One module owns it.
// Slice 6 replaces the constant below with `parseReleasePin(...)` fed from help/release-status.md and
// releases.json; nothing outside this file changes because consumers only call `describeBuild`.

const hex = /^[0-9a-f]{7,40}$/;

export const pinSchema = z.discriminatedUnion('kind', [
  z.strictObject({ kind: z.literal('development'), ref: z.string().min(1), commit: z.string().regex(hex) }),
  z.strictObject({ kind: z.literal('release'), tag: z.string().regex(/^v\d{4}\.\d{2}\.\d{2}$/) }),
]);

export type ReleasePin = z.infer<typeof pinSchema>;

export function parseReleasePin(raw: unknown): ReleasePin {
  return pinSchema.parse(raw);
}

export const RELEASE_PIN: ReleasePin = parseReleasePin({
  kind: 'development',
  ref: 'main',
  commit: 'cc36acf5e',
});

export type BuildDescription = { readonly label: string; readonly note: string };

export function describeBuild(pin: ReleasePin): BuildDescription {
  if (pin.kind === 'release') return { label: pin.tag, note: 'public release' };
  return { label: `${pin.ref} @ ${pin.commit}`, note: 'development build, not a public release' };
}
