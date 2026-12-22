// The facts the "Everything is an action" section shows. Typed data, so the server-rendered diagram, the animated
// scene and the tests read one source. Every command and action name below must appear in the docs corpus
// (tests/actions.test.ts reads website/src/content/docs). The output list is a shortened sample, labelled as one.

/** The doors to the one list of actions. Names the docs use: concepts.md ("action palette, CLI, socket API, and MCP"). */
export const CALLERS = [
  { id: 'palette', label: 'palette', text: 'the action palette in the window' },
  { id: 'cli', label: 'seyalctl', text: 'the command line' },
  { id: 'mcp', label: 'MCP', text: 'agents, through seyal-mcp' },
] as const;

export const REGISTRY_LABEL = 'action registry';

/** The command the diagram types. `seyalctl` is the headless runtime's CLI (reference/headless.md). */
export const SAMPLE_COMMAND = 'seyalctl actions.list';
/** The desktop spelling of the same call (reference/cli.md). */
export const DESKTOP_COMMAND = 'seyal --ctl actions.list';

/** A shortened sample of what a list of actions contains. Real action names; the real list is longer. */
export const SAMPLE_ACTIONS = ['actions.list', 'api.schema', 'agent.explain'] as const;

/** Every command or action name shown, for the docs check. */
export const SHOWN_NAMES: readonly string[] = [SAMPLE_COMMAND, DESKTOP_COMMAND, 'seyal-mcp', ...SAMPLE_ACTIONS];
