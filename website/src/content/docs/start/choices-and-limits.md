---
title: Choices and limits
description: What Seyal does on purpose, what is built today, what is planned, and how well each part has been tested.
---

**Not in release 2026.12.16** for the parts that describe the development branch; each section says which. Evidence words used here: **live** means a real program, account or machine; **stand-in** means a test with a substitute; **not tested** means neither. Planned means not built.

## Agents

Seyal says an agent is supported only for what it can show. Two agents, Claude Code and Codex, have screen rules, hooks, resume and MCP registration. Six more (Gemini CLI, OpenCode, Amp, Pi, Droid and GitHub Copilot CLI) only launch. Any other agent runs as an ordinary terminal program, or you can add it with a [profile file](/agents/agent-profiles/). When Seyal cannot tell what an agent is doing, it shows **unknown** instead of guessing. Evidence: stand-in; live sessions with real agents have not been run. Planned: a conformance table with one row per agent.

## Remote machines

Seyal uses your own `ssh`. It starts no network service of its own. Saved hosts, remote commands and files and port forwards exist; a forward is opened by `ssh` on your loopback unless you ask for more, and asking needs approval. Not built: one window showing several machines at once. Evidence: a real loopback ssh server was exercised; real remote machines have not been tested. See [connecting machines](/terminal/connecting-machines/).

## After a restart

Your layout and each pane's folder return with a fresh shell. Seyal never runs a program again unless you choose it: after a restart it can offer to resume a program that reported how to resume, once, and only that one starts when you choose it. That is the default, and a person can turn the offer off. Not built: an opt-in to resume agents automatically. Evidence: stand-in. See [session state](/terminal/session-state/).

## Several agents working together

Seyal has no mandatory lead agent. A person or an agent can hand work to another agent, hand over a session, send mail or fan out a message; these use the same actions and permissions for everyone, and Seyal itself does not plan the work. See [coordination](/agents/coordination/). Evidence: stand-in. Not built: teams and workflows defined as data files.

## Permissions

An approval is tied to the caller, the exact action and its parameters, expires, and can be used once. Settings that grant authority change only when a person answers. The limit is stated plainly: scopes narrow what a well-behaved program may ask, but a program running as your own user is not isolated from Seyal's socket, and plugins run with your rights and are not sandboxed. Evidence: stand-in; the test with a second operating-system user has not been run. See [security](/configure/security/).

## Packs

All six packs are on by default and only a person switches them. See [packs](/configure/packs/). Evidence: stand-in. **Not in release 2026.12.16.**

## Network and credentials

Seyal sends no telemetry and opens no network port. Update checks are off by default. Every request and every outside program Seyal can start is listed in [network and data](/reference/network-and-data/) (**Not in release 2026.12.16**). There is no account. Evidence: source scan (stand-in); a packet capture of an idle install has not been run.

## What is tested

Claims here are made at the level they were tested. The release was run on Apple Silicon macOS only; the agent browser was verified headless on Linux only. See [release status](/help/release-status/) for the full list.
