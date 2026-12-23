---
title: Compatibility promise
description: Which Seyal names and formats will not break, how changes are made, and how clients and the service agree on what they support.
---

**Not in release 2026.12.16.** This page describes the development branch. Most of the registry below is a proposal: where something is planned and not built, the table says so.

Seyal keeps a registry of the names and file formats that scripts, agents, plugins and other clients depend on. The rule for anything in it:

- It ships with a version and a stated policy for fields it does not know.
- A change needs a written design note first.
- **Additive** changes are allowed: new optional fields, new values with a documented fallback, new names.
- **Renaming, removing or re-typing** is a breaking change and is not made.

## What is frozen today

| Name or format | Promise |
| --- | --- |
| Action names such as `hooks.install`, `integration.*`, `agent.presets`, `agent.delegate`, `agent.handover` | Never removed or renamed. New verbs wrap them. A test compares names and policy attributes with a recorded snapshot. |
| The error code `disabled` | The code never changes meaning. |
| The hook marker `# seyal-hook` | The text never changes; removal touches only entries that carry the marker. |
| Environment variables `SEYAL_CLI` and `SEYAL_PANE` | Names never change. |
| Plugin manifest | Has `version`, `state_version` and a minimum core version. Unknown fields are tolerated. |

## Planned, not built

Not yet declared frozen: the `packs.<id>` keys, the `pack.changed` event and the detail on the `disabled` refusal (all three exist in the code; see [packs](/configure/packs/)), the TOML profile schema as a frozen v1 (see [agent profiles](/agents/agent-profiles/)), Designed only, not in the code: run records and the `run.*` actions, usage records, team and context formats, and a pack and feature list in the greeting. Ids and names reserved this way are never reused.

## How clients and the service agree

When a client connects, the `core.hello` exchange negotiates what each side supports. Today that negotiation exists. Not built: adding the list of packs and feature flags to it. The rule for clients is to ignore a flag, field or event kind they do not know, so a newer service does not break an older client, and a newer client falls back when the service lacks a feature.

## What this does not promise

The promise covers the registry only. Anything not listed there, including the wording of messages and the layout of the window, can change between releases. Release notes and [release status](/help/release-status/) say what changed.
