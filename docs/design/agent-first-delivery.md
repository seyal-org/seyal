# Agent-first delivery plan

Decision: prioritize local agent orchestration and everyday connection/workspace productivity over open-ended performance optimization. This is a prioritization plan, not a new feature catalog. Release scope, dates and gates are owned by #2; the foundation acceptance index and current dispositions are in #3; connections are owned by epic #445. Status and implementation evidence remain in docs/status.md and the issues. Existing tickets are the requirements.

## Delivery order and ticket map

1. Finish the engineering foundation (#3) and the release gates in #2 before expanding local orchestration; do not waive an existing mandatory gate. Performance (#150, #136) is qualified and closed: further optimization needs a measured regression, user problem or security/reliability need. No new benchmark framework or VT project. Resource/soak (#149) and recovery (#147) stay as recorded in their issues.
2. Local agent foundation: #7, #86–#88, #92–#94, #265–#268, #286. Follow existing dependency order in [agent-platform](agent-platform.md). Profiles, authoritative lifecycle, generic PTY fallback, scoped typed actions, reliable attention (#143, #85), persistent run identity. Distinguish reported/inferred/observed state and unknown outcomes.
3. Real orchestration: #89, #134, #273–#276, #282, #283, #287–#289. One qualified lead delegates to two independent workers, including Bob where supported; distinct tasks, readiness, bounded context, correlated results, follow-up, verification and synthesis. Test human drafts, approval, cancellation, timeout, stale output, prompt injection, independent worker progress and nonblocking waits. Worktree isolation is not a security sandbox; preserve #91 and existing authorization. Reproduce #374 findings and route confirmed defects into existing tickets; do not silently change its unscheduled status or alpha scope. Use existing reference workflow in [agent-orchestration](agent-orchestration.md).
4. Management and interoperability: #277–#281, #269–#272, #285, #290–#292, #165. Optional agent overview, jump to attention, run tree, audit, retention, headless takeover, ACP where qualified, CLI/MCP/UI parity. Provider-native authentication, no private transcript scraping, no automatic approval. Keep provider support evidence in #88 and existing provider tickets; no mandatory A2A or new orchestration engine.
5. Connections follow epic #445 and its phases (CONN-001 to CONN-015); this plan adds no connection scope. Hard rules from #445 apply: no hidden remote activity, the user's OpenSSH config, agent and kubeconfig stay the source of truth, no Seyal key store, and team sharing is out of scope. Workspace restore distinguishes live process, layout-only restore and explicit restart (#147). No credential vault, cloud catalog or Kubernetes dashboard.

## Acceptance and boundaries

Use existing issue acceptance and exact-head evidence, not duplicate tickets. Test mixed local development, SSH, Kubernetes and agent workspace; two disposable SSH hosts and two context aliases, favorites/recents persistence, missing profile, host-key rejection, isolated context selection, window reopen and attention. Test actual authenticated agents with documented versions and capability limits; unavailable access is a blocker, not a pass. Preserve existing milestone assignments and the dates in #2; prioritize orchestration after existing gates. Remote daemon/mobile (#4) and team collaboration (#6) remain separate. No paid provisioning, telemetry requirement or new provider subscriptions.

## Essential follow-up

Review #374 against #89/#134/#143 before claiming real orchestration is ready. Record reproducible defects, link existing fixes, and escalate any confirmed release acceptance failure (#2) to the maintainer. Do not expand the release scope merely because additional scenarios are conceivable.

## Foundation handoff

#3 is the acceptance index; its current dispositions live there, not in this document. After the explicit internal handoff, the next engineering focus is real local multi-agent orchestration and management, followed by daily-driver connection productivity. No automatic approval or release authorization.
