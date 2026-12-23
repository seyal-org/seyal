// Process-state vocabulary, exactly as the app shows it (docs/design/design-system.md, chips; docs/agents.md).
// A chip is a dot plus text, never colour alone. `tone` names the design token the word is drawn in.
// No dependencies, so client components can import it. site/claims.ts re-exports it.
export const PROCESS_STATES = {
  working: { label: 'Working', tone: 'working' },
  needs: { label: 'Needs input', tone: 'needs' },
  done: { label: 'Succeeded', tone: 'done' },
} as const;
export type ProcessState = keyof typeof PROCESS_STATES;
export const PROCESS_STATE_KEYS = Object.keys(PROCESS_STATES) as ProcessState[];
