# Fresh-install shared MCP profile

Status: approved by the owner, 2026-12-19. Core behavior: `mcp.grant` defaults on for a fresh installation. This is a narrow shared MCP profile, not an all-scope token or an approval to change consent settings. The setting remains visible and reversible through the existing settings interface and `settings.set`.

## Scope and gates

An untokened local MCP adapter receives the `mcp` profile only while `mcp.grant` is approved on. The profile has its existing `read`, `input`, `task`, and `control` scopes and the registry actions admitted by those scopes. It does not grant `approve`, secret or clipboard access, or remote-host targets. Tokens and inherited pane grants keep their own scopes and targets. Agent hooks, plugins, and broader grants remain explicit. Turning the setting off disconnects shared-profile adapters at their next call and stops their tracked work.

## Migration and configuration

A fresh install starts with the new default on. Before startup creates state, Core checks for durable installation evidence: settings, layout, or the existing layout/session high-water marks. Existing installations without an explicit `mcp.grant` retain the former implicit off choice; stored explicit on/off values and approved consent records remain unchanged. Core materializes that effective consent value in the shared settings map, so `get` and authorization do not fall through to the new default after restart. A missing or damaged settings store does not promote an installation when existing durable evidence remains.

The config file is not an authority source for consent. A config-only `mcp.grant` value that differs from the approved value stays held for a person to review under the existing consent flow. This applies on first start and after restart. Registration with installed clients does not alter the preference; a denied adapter can explain that the shared profile is off and ask the person to decide.

## Rationale

A person who installs an MCP client and Seyal can use their normal local workflows immediately, while the profile still limits Seyal's managed action surface and preserves a clear off switch. The same-user boundary remains: this profile is not OS process isolation and does not constrain arbitrary same-user programs.

## In the window

Settings > Agents shows the preference as one switch, "Integrate with installed agents", with a line naming the agents detected on the machine. The switch reads and writes `mcp.grant` through the same `settings.set` action, so it is subject to the same consent rules as any other client; per-agent detail stays in the config file. Turning it off disconnects shared-profile adapters at their next call. The MCP server's instructions tell an agent that sees "the mcp profile is off" to ask the person whether to turn it on, never to change it itself.

Registration with installed clients at startup (`integrations.auto_register`) runs only while `mcp.grant` is on; switching the integration on takes effect for registration at the next start (`seyalctl setup` registers at once). Registration never changes the preference.
