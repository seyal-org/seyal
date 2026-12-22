// zod schemas derived from the event registry, for tests and tooling. Never imported by the runtime chunk.
import { z } from 'zod';
import { EVENTS, ID_PATTERN, MAX_PROP_LENGTH, type EventName, type PropSpec } from './events.ts';

const field = (spec: PropSpec): z.ZodType => {
  if (spec.type === 'int') return z.number().int().min(spec.min).max(spec.max);
  if (spec.type === 'enum') return z.enum(spec.values as [string, ...string[]]);
  return z.string().max(MAX_PROP_LENGTH).regex(ID_PATTERN);
};

/** The zod object for one event's props. Unknown keys are stripped, as `parseEvent` does. */
export function eventSchema(name: EventName) {
  return z.object(Object.fromEntries(Object.entries<PropSpec>(EVENTS[name].props).map(([k, s]) => [k, field(s)])));
}
