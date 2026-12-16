# Agent conversations in Seyal

Seyal already has the actions needed for a conversation across two panes. The improvement is to guide assistants to those actions and make their readiness and prompt receipts reliable enough to automate.

## Verification

Verified Seyal Core at `be1aa1d` on macOS. The isolated runs used separate homes, project directories, state, and Unix sockets. The local Codex CLI was 0.177.3 and Claude Code was 2.1.332.

| Check | Result |
| --- | --- |
| Two panes, two messages per pane, visible replies, cleanup | Passed through the CLI using `agent.start`, `agent.prompt`, `session.wait`, and `agent.close` with real PTYs and deterministic shell fixtures. |
| Existing blocked state | A fresh blocked report caused `agent.prompt` to reject the call before submission. |
| Output search | Verified visible substring matching against a unique fixture response. |
| Old completion on a living PTY | Reproduced. Set `agent.report` to `done` for a live fixture, then call `agent.prompt` with `wait:true`. The response says `outcome:"exited"` while `session.read` says `exited:false`. |
| Real CLI startup with a clean home | Both agents rendered startup screens. Codex was reported idle and ready while its sign-in choices were visible. Claude was also reported idle with its welcome screen visible. |

The isolated Seyal MCP server advertised placement but omitted anchor, direction, startup wait, and a direct agent-close tool from its 21-tool curated catalog. The action registry offers those controls. The prior live Seyal chat separately verified authenticated Codex and Claude replies through raw pane operations. The verification run tested real CLI startup and fixture prompts. It did not measure authenticated reply latency, GPU performance, or remote behavior.

Seyal's `agent_lifecycle`, `agents_ext` and `agents_finish` suites returned 59 passes, one failure and one ignored test. The failure reproduced on its own. The Docker wrapper test expected `unknown` and got `screen_only` after the fixture printed the agent name. The classification still reported `confirmed:false`. Track this separately under AGT-033.

## Where Seyal stands

- **Seyal** can launch the program directly in a new PTY, choose its placement, set an explicit working directory, and assign an isolated worktree. The same actions are available through Core's registry and exposed to CLI and MCP. Agent handover adds explicit context, parent/child permissions and result mail. Group wait supports any/all. Prompt guards protect human drafts and held panes, and approval handling can bind an explicit answer to a fingerprint. The targeted suites exercise those lifecycle and coordination paths. [Existing action map](../agent-lifecycle-actions.md)
- **Wider qualification.** Broader built-in harness detection, a saved-SSH-machine workflow, and a plugin marketplace need separate qualification. Seyal has configurable manifests, host actions, and plugin staging and activation. Existing-shell launch is a deliberate Seyal design choice. Client-local seen state is already tracked as MUX-026. [Seyal backlog](../../terminal_feature_backlog.csv)

## Implementation brief

**User story.** A chat assistant can open two named agent panes with the requested arrangement and working directory, send a greeting and then a follow-up based on each reply, and close exactly the panes it created. It can tell the user when a pane is starting, needs input, has settled after the current submission, or has exited.

**Options.** A two-agent conversation action could reduce call count, but it would introduce workflow state and policy specific to one use case. Improving the existing lifecycle actions benefits single-agent, multi-agent, and interactive clients. Keep pane actions for raw PTY control and use existing agent actions for this workflow.

1. **Discoverability and schema.** Update `mcp_tools.rs` and `integrations.rs` so requests for an interactive coding agent in a pane lead with `agent.start`. Show one task recipe using start, prompt with wait, read when needed, and scoped close. Align the curated start schema with supported placement and readiness arguments, including `anchor`, `dir`, `focus`, `wait_ready`, and `ready_timeout_ms`. Surface agent close in the recipe and use `seyal_call` for actions outside the curated profile. Verify curated, full, and deployed tool descriptions.
2. **Readiness and stable identity.** Reuse the same lifecycle observation for start, get, prompt, and wait. Recognize known setup, login and approval screens through existing manifests. A quiet nonempty screen can be displayed as such, but input readiness needs affirmative evidence. Return blocked, exited or uncertain with bounded evidence when those are the facts. Bind queued first prompts and any handover using the same helper to the original session so a replacement with the same name cannot receive them. Start in a new PTY as today.
3. **Input admission.** In `session.rs` and its PTY input handling, enqueue paste and encoded Enter as one operation with the existing bracketed-paste rules. Apply the blocked, human activity, and holder guards at admission. Report queue rejection, closure, and any uncertain delivery without implying the prompt ran. Validate before sending bytes.
4. **Observe the submitted turn.** In `agents_api.rs` and `agents_ext.rs`, pin the target session and snapshot its state and report sequence before admission. Require fresh lifecycle or adapter evidence before declaring the submission settled. An old `done`, a pre-existing working turn, input echo, or a repaint is insufficient. Distinguish reported completion, a newly observed block, actual process exit, no fresh activity, and a deadline with work in progress. Return a provider turn ID only when the evidence correlates it to this submission. Keep text bounded, apply existing read policy and redaction, and label the source. Add optional `until` to the existing prompt-and-wait action and CLI with registry and MCP tests. Preserve existing fields and document any corrected semantics.
5. **Evidence and cleanup.** Add hermetic regressions for the reproduced stale-`done` case, process exit, startup setup screens, custom manifest state, stale turn IDs, concurrent writers, blocked input, deadline, and reused names. Add a two-pane CLI/MCP test that asserts distinct IDs, exact prompt delivery and verified cleanup. Poll with deadlines. Use a disposable authenticated session for a smoke run when one is available. Keep pane/agent scopes and confirmation behavior intact. Results were recorded in the former `docs/status.md` (see `git log -p -- docs/status.md`).

For a standalone repro, start a fixture that remains alive and reads lines. Submit `agent.report {agent, state:"done", seq:1}` with authorized local control. Immediately call `agent.prompt {agent, text:"hello", wait:true, timeout_ms:2000}`, then `session.read` for the returned session. The receipt must never say `exited` while that PTY remains alive, and a prior report must never satisfy the current wait.

### Follow-up work

- Add a bounded recent-output wait with literal or regex matching and an optional generation baseline if scripting actual build logs needs it. Seyal's current `session.wait` supports a visible substring and generation waits.
- Investigate long answers independently. Start with existing agent history and structured thread APIs. Check a full alternate-screen answer, preserve viewport and user input, and gate any active collection on an explicit request and a compatible idle agent.
- Use AGT-015/018 for harness qualification and MUX-026 for client-local seen state. Benchmark remote reconnection, plugin UX, and renderer performance separately.
