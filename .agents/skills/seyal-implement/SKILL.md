---
name: seyal-implement
description: Implement a selected Seyal issue, bug fix, or agreed plan and prepare the candidate for independent review with local test evidence.
---

# Implement Seyal work

1. Gate check before any edit. Identify the GitHub issue this work implements; if none exists, open one with the requirement and acceptance criteria first. Read it with `gh issue view`, and check that the planned change matches its scope and acceptance criteria. If it drifts, stop and either update the issue (with the user's agreement) or split the extra work into a new issue. Then assign the issue to the person implementing it with `gh issue edit NUMBER --add-assignee @me`. If it is already assigned to someone else, ask before reassigning. Repeat the scope check against the full diff before opening the PR, and link the issue in the PR (`Closes #NUMBER` only when the PR fully satisfies it).
2. Read [AGENTS.md](../../../AGENTS.md) and confirm the requested change, acceptance criteria, and owned paths against existing work. For a substantial or unresolved change, use [seyal-plan](../seyal-plan/SKILL.md) before editing. Follow the checkout and worktree instructions for any delegated work.
3. For user-facing UI, UX, theme, typography, layout, onboarding, or customer website work, follow [seyal-ui-design](../seyal-ui-design/SKILL.md), including before/after rendered evidence and affected interaction checks. Keep the approved visual direction and report unavailable qualification.
4. Deliver the smallest working slice through the affected entry points. Reuse existing actions and contracts, preserve the Core and Term boundary, and cover applicable failure and cleanup behavior. Record intentional behavior changes in the issue or PR and keep backlog IDs stable.
5. Follow [engineering checks](../../../docs/engineering.md) for the actual diff and use isolated test state. Map changed behavior to assertions, exercise relevant failure paths, and inspect the full diff against the intended base. Update the customer docs for any user-visible change in the same PR, verify their commands against your build, and run `make docs-check`. Use [performance qualification](../../../docs/performance.md) for milestone close and focused measurements for performance fixes.
6. Record the tested commit, commands, outcomes, skipped checks, and unverified coverage in the PR. Hand the proposed revision to a non-author for [independent review](../seyal-review/SKILL.md). Address findings and rerun affected checks on the updated candidate.
