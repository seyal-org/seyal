# MCP Tool Permissions

When Claude opens a Seyal pane and uses Seyal tools through the MCP server, it needs appropriate permissions.

## Permission Rules

The MCP adapter holds the `mcp` profile (`crates/seyal-core/src/profiles.rs`, listed by `core.info.profiles`): scopes `read, input, task, control`, and exactly the registry actions they resolve to, except `job.start` and `script.exec` (an arbitrary argv is `control` and no profile reaches it). It can observe settings, configuration, key bindings and plugins but never change them (so it cannot flip its own `mcp.grant`; that setting also needs scope `approve`), and it never reaches tokens, secrets, plugin lifecycle, the clipboard, `approval.*` or remote hosts. Consequence: it cannot ask for an approval (`approval.request` is an authority action); `request.create` still lets it put a question to the person. Actions that plugins or extensions register later are admitted by scope (`@dynamic`).

**Same-user equivalence.** `session.run`, `session.send_text`, `agent.start` and similar let the adapter run anything the user can run in a terminal; `gate.record` and `publish.confirm` let it record a claimed result or confirm its own push. `gate.require` (including `allow_claimed`, and the command stored for each check) needs `approve`, which the profile does not hold, and `gate.run` runs only that stored command. That is the documented same-user limit, not a boundary; the profile limits Seyal's own surface, it is not a sandbox.

**Remote hosts.** A token that names `hosts` extends the adapter to the host-targeted actions (`host.exec`, `host.status`, ...) for exactly those hosts; `host.add`, `host.edit`, `host.remove` and `host.api` are never included.

**Shared profile default.** Fresh installations enable `mcp.grant`; existing installations preserve their previously approved choice, including the historical implicit off ([design note](design/agent-integration-default.md)). Turning it on/off uses Settings > Agents > Integrate with installed agents, or `seyalctl settings.set '{"key":"mcp.grant","value":true}'` or `false`. Without this shared profile, a scoped token, or an inherited pane token, every tool call returns the reason it is denied. Issued tokens remain explicit: `token.issue {profile:"mcp", ttl_secs, ...}` previews actions, scopes, targets and expiry and saves nothing; repeat with `confirm:true` and the returned `digest` to save exactly what was reviewed. Agent-hook and plugin grants must name sessions or panes. A connection binds one token; a grant names a subject, and a presenter that names a different `subject` is refused (a presenter that names none is not checked).

**Opting out.** Turning `mcp.grant` off can immediately stop work owned by the shared grant. It also cuts off adapters already connected without a token at their next call (they get `auth_failed` and re-check on the call after), and ends a wait already in progress (`job.wait`, `agent.wait`, `session.wait` and the like) with `auth_failed` instead of a result. What they scheduled or queued stays stopped if you turn it on again: that is a new opt-in (**Not in release 2026.12.16**). A shared CLI reset that includes `mcp.grant` turns it off in release 2026.12.16 and enables it on the development branch (**Not in release 2026.12.16** applies to enabling it). The opt-in is kept in `settings.json`: if you put back a copy of that file (or run `state.rollback {store:"settings"}`) from before you turned `mcp.grant` off, you restore that opt-in too, and stored work that had not come due in between runs again. Turn `mcp.grant` off after such a restore if you do not want that.

**Revoke.** `token.revoke {token_id}` or `token.revoke_subject {subject:"*"}`: the adapter's connection is closed at its next request, and anything it scheduled stops.

**Isolation.** The adapter is the same OS user as Seyal: scopes and actions limit a well-behaved agent, they are not a sandbox (`isolation: same_uid_not_isolated`).

**Approvals of child agents.** A routed agent prompt is answered only with `approve` (`request.answer`, `agent.answer`), and `request.cancel` on it needs `approve` too, so an agent cannot dismiss it. The `control` scope of the shared profile can still load detection rules with `agent.manifest_load`, but a rule that answers (keys), is marked `auto`, or removes or changes an existing blocked rule needs `approve`. While a child's prompt is open, a caller without `approve` is refused every `input` action that could type the answer (`session.send_key`, `send_text`, `type_text`, `paste`, `mouse`, `wheel`, `click_cursor`, `buffer.paste`, `tape.run`, `agent.keys`, `agent.prompt`, `pane.broadcast_text`); `agent.interrupt` stays allowed (stopping is the safe direction). The gate is Core's, not an OS boundary: a process of the same user outside Seyal can still write to the pty.

### Environment Variables

The adapter respects:
- `SEYAL_SCOPES`: narrow the profile further (e.g. `SEYAL_SCOPES=read,input`); it cannot widen it
- `SEYAL_TOKEN`: use a granted token; its scopes, actions and targets bind the adapter
- `SEYAL_PANE_TOKEN`: inside a Seyal pane, the pane's own token
- `SEYAL_MCP_PROFILE=full`: list every tool the grant can call (the grant is unchanged)

## Reducing permission prompts

Claude Code asks before each MCP tool. Seyal never writes your `~/.claude/settings.json` for you except hook entries through `hooks.install` (diff only until `confirm:true`; `seyalctl hook install claude --yes`). To pre-approve tools, edit the Claude Code permission settings yourself; the tool names are `mcp__seyal__<tool>`, where `<tool>` comes from `tools/list` (curated: `seyal_session_read`, `seyal_session_wait`, `seyal_layout_get`, `seyal_agent_list`, ... with `seyal_call` as the generic escape hatch). Each action's scope is shown by `seyalctl help <action>`; approve only read-scope tools unattended.
