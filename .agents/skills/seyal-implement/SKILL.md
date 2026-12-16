---
name: seyal-implement
description: Implement a selected Seyal issue, bug fix, or agreed plan and prepare the candidate for independent review with local test evidence.
---

# Implement Seyal work

1. Read [AGENTS.md](../../../AGENTS.md) and confirm the requested change, acceptance criteria, and owned paths against existing work. For a substantial or unresolved change, use [seyal-plan](../seyal-plan/SKILL.md) before editing. Follow the checkout and worktree instructions for any delegated work.
2. For user-facing UI, UX, theme, typography, layout, onboarding, or customer website work, follow [seyal-ui-design](../seyal-ui-design/SKILL.md), including before/after rendered evidence and affected interaction checks. Keep the approved visual direction and report unavailable qualification.
3. Deliver the smallest working slice through the affected entry points. Reuse existing actions and contracts, preserve the Core and Term boundary, and cover applicable failure and cleanup behavior. Record intentional behavior changes in the issue or PR and keep backlog IDs stable.
4. Follow [engineering checks](../../../docs/engineering.md) for the actual diff and use isolated test state. Map changed behavior to assertions, exercise relevant failure paths, and inspect the full diff against the intended base. Use [performance qualification](../../../docs/performance.md) for milestone close and focused measurements for performance fixes.
5. Record the tested commit, commands, outcomes, skipped checks, and unverified coverage in the PR. Hand the proposed revision to a non-author for [independent review](../seyal-review/SKILL.md). Address findings and rerun affected checks on the updated candidate.
