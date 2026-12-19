# Agent integration is on by default

Status: decided with the owner (Settings pass, 2026-12-19). Changes the default of `mcp.grant` from false to true.

## What it grants

With `mcp.grant` on, an MCP adapter that connects without a token holds the `mcp` profile (`profiles.rs`): scopes `read`, `input`, `task` and `control`, and exactly the registry actions they resolve to. An agent installed on the machine can then observe sessions, type into panes, run tasks and change the layout. The adapter is the same OS user as Seyal, so this is what that user can already do in a terminal ([mcp-permissions](../mcp-permissions.md)).

## What stays gated

Nothing about the gates changes. Approval gates for destructive and approval-required actions are unchanged: those actions still ask a person exactly as before, because the `mcp` profile never holds `approve` and the default of `mcp.grant` changes only whether an untokened adapter holds that profile (`profiles.rs`, `server.rs`), not what any action requires.

- Settings, configuration, key bindings, plugins, the clipboard and approvals are observe-only in the profile. The profile never holds `approve`, so an agent cannot turn `mcp.grant` on or off, change another consent setting, or answer an approval request.
- `mcp.grant` is a consent key: a config file edit or an action without the `approve` scope is held and asks a person ([consent hardening](consent-hardening.md)).
- Remote hosts stay outside the profile unless a token names them. Approval gates (`gate.require`, push confirmation) still ask a person.
- Narrowing still works: `SEYAL_SCOPES` in the client's environment, and tokens with their own scopes and expiry.
- A value a person already stored (on or off) is kept; only a fresh install gets the new default. The store keeps only explicit values, so an existing install with none would otherwise read the new default: on load, a consent key with no stored value whose approved value differs from today's default keeps the approved value (`Consent::pinned`), and a store from before the consent record that never set the grant is adopted as off, its default then (`previous_default`).

## Why

The window's Agents section is one switch, "Integrate with installed agents". The owner's rule is that a person who installs an agent and Seyal expects them to work together, and that the setting is plainly visible and reversible. Per-agent detail stays in the config file.

## Turning it off

Settings > Agents > Integrate with installed agents, or `seyalctl settings.set '{"key":"mcp.grant","value":false}'`. Adapters already connected lose access at their next call. The MCP server's instructions tell an agent that sees "the mcp profile is off" to ask the person to turn it back on, never to do it.

Registration with installed clients at startup (`integrations.auto_register`) now also requires `mcp.grant`; switching the integration on takes effect for registration at the next start (`seyalctl setup` registers at once).
