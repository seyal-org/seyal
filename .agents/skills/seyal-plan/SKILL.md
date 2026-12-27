---
name: seyal-plan
description: Plan a selected Seyal issue, feature, or substantial change. Use when asked to scope work, compare designs, or turn a requirement into implementable steps and acceptance checks.
---

# Plan Seyal work

1. Read [AGENTS.md](../../../AGENTS.md). Identify the requested outcome and relevant requirement issues (ID in the title) and decisions in [docs/adr](../../../docs/adr/). Check the current implementation and related issues or PRs before deciding what needs to change.
2. For user-facing UI, UX, theme, typography, layout, onboarding, or customer website work, read [seyal-ui-design](../seyal-ui-design/SKILL.md). Identify the approved visual contract, affected states and capture/interaction plan before proposing edits. Flag any material departure for owner approval.
3. For ambiguous or high-risk work, start a short asynchronous discussion in the existing issue before implementation. Summarize the proposed scope, behavior to preserve, acceptance checks and open questions; invite the relevant maintainers or contributors to resolve material decisions. Record the outcome in the issue and carry it into the plan. Keep straightforward fixes lightweight.
4. State the scope, behavior to preserve, affected packages and contracts, and the smallest working slice. For work spanning surfaces, trace the typed action from Core through the versioned client interface to the affected entry points. Flag unresolved requirements and prerequisites. Compare alternatives when the choice materially affects the plan. Write a short design note for consequential changes to authority, compatibility, or recovery.
5. Give ordered implementation steps and map acceptance criteria to observable behavior and verification commands. Use [engineering checks](../../../docs/engineering.md) to identify applicable integration and failure-path coverage. Include migration, recovery, or performance measurements when the change affects them. If the change is user-visible, name the customer docs it must update (pages, examples, screenshots) in the acceptance criteria. Call out verification that needs hardware or a platform currently unavailable.

Keep the plan proportional to the change. Use the issue or PR as the record when authorized. If the request also authorizes implementation, carry the plan into [implementation](../seyal-implement/SKILL.md) once the material decisions are resolved.
