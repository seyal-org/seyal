# Task (Codex): independent verification of the agent-conversation fixes — branch fix7
Owner's brief (verbatim; it was cut off at "...base the verdict only on what ra" — read the end as "...only on what ran"):

Work on Seyal Next. Follow `AGENTS.md`, preserve existing local changes, and read `docs/design/agent-conversation.md` for the prior Seyal vs. another product evidence.

Verify these two issues using isolated state and real PTYs:

1. Prompt wait can report a false exit. Keep a fixture PTY alive, report an earlier turn as `done`, then submit a new prompt with `agent.prompt` and `wait:true`. Check whether the receipt says `exited` while `session.read` still shows a live process.
2. Startup can report false readiness. Check whether a quiet sign-in or setup screen is marked ready to receive a task prompt.

If an issue still reproduces, implement the fix and add a targeted regression test. A prompt wait must require fresh activity tied to the submitted turn, and `exited` must reflect actual PTY exit. Startup readiness must distinguish setup or sign-in from a prompt-ready session. Preserve existing CLI and MCP behavior and permissions.

Run the targeted tests and verify a two-pane, two-turn workflow through CLI and MCP. If disposable authenticated sessions are available for both products, run the same Codex and Claude workflow on Seyal and another product. Check startup readiness, prompt delivery, reply capture, follow-up waits, and cleanup. Keep the owner's running sessions untouched.

Record the tested commit, commands, results, and gaps in `docs/status.md`. Give a verdict for interactive use and scripted follow-ups separately. If the authenticated comparison is blocked, report the blocker and base the verdict only on what ran.

## Context from the coordinator
This branch (fix7) is based on `integrate`, which already contains another session's fix for both issues (fix5: fresh-evidence wait, process-exit-only `exited`, auth-screen readiness, atomic paste+Enter). You did not write it: treat it as unverified and try to break it. Do NOT assume it works; reproduce each scenario with a real PTY and report what you saw. Authenticated products: `claude` and `codex` CLIs exist on this machine and are signed in; use disposable sessions in a private Seyal state (private HOME is NOT possible for sign-in, so set only SEYAL_STATE_DIR/SEYAL_SOCKET private and keep the real HOME), small cheap prompts ("say hi"), close what you open. another product is available as the `another product` CLI: use only new panes you create (never the owner's panes `w1:*` existing ones; list first, create your own tab/workspace, close only those). Never kill/stop seyal or another product processes you did not start. Real CARGO_HOME/RUSTUP_HOME. Short final note (<= 10 lines): tested commit, exact commands, what ran, blockers.
