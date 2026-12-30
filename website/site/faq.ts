import type { DownloadState } from './releases-schema.ts';
import { doc } from './sources.ts';
import { PRODUCT_DESCRIPTION } from './product.ts';

// FAQ answers, from website/CONTENT.md section 4. Each answer is plain text (backticks mark code) so a
// later slice can emit the same strings as FAQPage JSON-LD: the markup must equal the visible text.
// Every answer lists the repository files it rests on; tests/sources.test.ts checks that they exist.
// Two answers depend on the download state; they are written for each state.

export type FaqItem = {
  readonly id: string;
  readonly question: string;
  readonly answer: string | Readonly<Record<DownloadState, string>>;
  readonly sources: readonly string[];
};

const NOT_YET =
  'This build of the site lists no public release. Check the releases page on GitHub, or build it from source.';
const AVAILABLE = 'Yes. The Download page lists the current release and how to verify it.';

export const FAQ: readonly FaqItem[] = [
  {
    id: 'what-is-seyal',
    question: 'What is Seyal?',
    answer:
      `${PRODUCT_DESCRIPTION} The window is a client of the service: close it and the shells keep running.`,
    sources: [doc('start/overview.md'), 'docs/status.md'],
  },
  {
    id: 'is-it-an-ide',
    question: 'Is it an IDE?',
    answer:
      "No. It has no editor. It shows changed files and a diff beside your terminal, lets you browse files and insert a file's path into the shell, and opens a diff in a pager pane. Use your editor in a pane or beside Seyal.",
    sources: [doc('terminal/git-review.md')],
  },
  {
    id: 'which-agents',
    question: 'Which coding agents work?',
    answer:
      'Any agent that runs in a terminal runs in a pane. Built-in launch profiles: Claude Code, Codex, Gemini CLI, OpenCode, GitHub Copilot CLI, Amp, Pi, Droid and IBM Bob Shell. Built-in screen rules: Claude Code, Codex, Gemini CLI, OpenCode and GitHub Copilot CLI. Optional hooks: Claude Code, Codex and IBM Bob Shell. Automatic MCP registration: Claude Code and Codex. You can add other agents with a profile of your own. Claude Code, Codex and OpenCode were checked in live runs on one Mac; the others have not been run live.',
    sources: [doc('agents.md'), doc('help/release-status.md')],
  },
  {
    id: 'agents-together',
    question: 'Can agents work together?',
    answer:
      'Yes. An agent in one pane can give a task to another agent, wait for the result and send a follow-up. A worker can get its own Git worktree, so two agents do not write in the same folder. By default each worker runs in a pane you can see and take over. Seyal does not choose a lead for you and does not require one. This is experimental: see Release status for what was tried with real agents.',
    sources: [doc('agents/coordination.md'), doc('agents.md'), doc('help/release-status.md')],
  },
  {
    id: 'close-the-window',
    question: 'What happens when I close the window?',
    answer:
      'The service keeps your shells running. Reopen the window and you are in the same live shells. If the service itself stops (`seyal --stop-all`, a crash or a reboot), Seyal restores the layout and working directories with fresh shells. `quit.behavior` sets whether Cmd+Q asks, keeps the shells or stops them.',
    sources: [doc('terminal/session-state.md')],
  },
  {
    id: 'agent-needs-me',
    question: 'How does Seyal know an agent needs me?',
    answer:
      "From two sources. It reads the screen with detection rules (Observed), and it accepts reports from the agent's hooks (Claimed). It shows which source each state came from. A status helps you navigate: check the pane, the tests and the diff before you trust it. A system notification fires when an agent blocks or finishes, unless its pane is already in front of you.",
    sources: [doc('agents.md'), doc('terminal/notifications.md')],
  },
  {
    id: 'scriptable',
    question: 'Is it scriptable?',
    answer:
      "Yes. Every feature is a typed action in one registry. Use `seyal --ctl <action> '<json>'`, the framed JSON protocol over the local socket, or MCP. `actions.list` lists the actions and `api.schema` describes their inputs. The CLI exit codes are documented.",
    sources: [doc('reference/cli.md'), doc('reference/socket-api.md'), doc('agents/configuration.md'), 'docs/adr/0002-agent-native-api.md'],
  },
  {
    id: 'without-a-window',
    question: 'Does it work without a window?',
    answer:
      'Yes. Seyal Core (`seyald`, `seyalctl`, `seyal-mcp`) runs sessions, jobs and actions without a GPU. `seyald --print-unit launchd|systemd` prints a service unit for you to review.',
    sources: [doc('reference/headless.md')],
  },
  {
    id: 'platforms',
    question: 'Which platforms?',
    answer:
      'Apple Silicon macOS only for the desktop app. Linux arm64 runs the core and compatibility tests in a container, with no desktop build. Intel Macs and Windows are not supported.',
    sources: [doc('help/platforms.md'), 'docs/status.md'],
  },
  {
    id: 'can-i-download',
    question: 'Can I download it?',
    answer: { 'no-public-release': NOT_YET, 'prerelease-available': AVAILABLE, stable: AVAILABLE },
    sources: [doc('start/install.md'), 'README.md'],
  },
  {
    id: 'data-collection',
    question: 'Does Seyal collect data?',
    answer:
      'No telemetry and no analytics. The only network call Seyal makes by itself is the update check: it runs when you ask for it (palette: check for updates, or `seyal --ctl update.latest`) or, if you turn on `update.auto_check` (off by default), once a day at startup. It is one HTTPS GET of the latest-release document at `update.release_source`, or at the project\'s GitHub address when that is empty, with the User-Agent `seyal-update-check` and no other identifier. All other network traffic happens only when an action you or an agent calls asks for it: your commands and the agents you start, ssh to remote hosts, git push, the agent browser, and plugins or hooks that run their own programs. The Core actions `update.check` and `market.*` read local files and verify signatures; they never download. State lives in `~/.local/state/seyal-next` and config in `~/.config/seyal/config.toml`.',
    sources: [doc('help/support.md'), 'docs/security.md'],
  },
  {
    id: 'terminal-engine',
    question: 'How does it relate to its terminal engine?',
    answer:
      'Seyal parses terminal output with libghostty-vt, a library from an open-source terminal project. It draws the cells with its own wgpu renderer. It is not a fork. It can import colour themes in that project\'s file format and read its terminal config\'s theme (`term.theme = "terminal_config"`).',
    sources: ['docs/adr/0001-renderer.md', 'docs/config.md', doc('configure/config-reference.md')],
  },
  {
    id: 'safe-for-agents',
    question: 'Is it safe to give an agent access?',
    answer:
      "Access is scoped, with limits. A program that Seyal identifies as running inside a pane can reach only its own pane unless you give it a token, and a program in a managed job can only read. That holds only while Seyal can identify the program: a same-user program that Seyal does not recognise as inside a pane or job holds every scope, because the service trusts your account. Tokens expire and can be revoked. The shared MCP profile can never approve actions, read secrets, use the clipboard or reach remote hosts. Approvals cover one exact call. Seyal does not sandbox programs: they run as you.",
    sources: [doc('configure/security.md'), 'docs/security.md', doc('reference/mcp.md')],
  },
  {
    id: 'remote-machines',
    question: 'Can I use remote machines?',
    answer:
      'Run `ssh` in a pane as usual. Quick Connect opens an address or a saved host, and the Connections view keeps hosts, forwards, keys and Kubernetes contexts together. These are experimental: they were tested with a local SSH server and stand-ins, not with real remote machines or clusters. There is no remote network transport for the Seyal service itself.',
    sources: [doc('terminal/connecting-machines.md'), doc('help/release-status.md')],
  },
  {
    id: 'update-uninstall',
    question: 'How do I update and uninstall?',
    answer:
      'Seyal checks for a newer release when you ask, or once a day if you turn on `update.auto_check`, and it never downloads one. Install updates through Homebrew or a new ZIP. To uninstall: `seyal --stop-all` (this ends all shells; the beta command is `seyal-beta`), then remove the cask or the app. Settings and state stay on disk until you delete them.',
    sources: [doc('help/updates.md'), doc('start/install.md')],
  },
  {
    id: 'report-a-problem',
    question: 'How do I report a problem?',
    answer:
      'Use the "Report a problem" link at the bottom of any page. It opens a short form on GitHub. Reports are public, so remove passwords and private data first. For a security problem, use the private form on the Security page.',
    sources: [doc('help/support.md'), 'SECURITY.md'],
  },
  {
    id: 'licence',
    question: 'What licence?',
    answer: 'Apache License 2.0. The source is at github.com/seyal-org/seyal.',
    sources: ['LICENSE', 'README.md'],
  },
];

export function answerFor(item: FaqItem, state: DownloadState): string {
  return typeof item.answer === 'string' ? item.answer : item.answer[state];
}
