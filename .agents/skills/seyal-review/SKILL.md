---
name: seyal-review
description: Independently review a Seyal PR or commit against its requirements and test evidence, or challenge a proposed implementation plan before coding.
---

# Review Seyal work

Read [AGENTS.md](../../../AGENTS.md), the applicable requirements and decisions, and [engineering checks](../../../docs/engineering.md). Keep the checkout read-only during review.

- For a plan, identify the plan version and check scope, architecture, feasibility, failure and recovery paths, and whether the checks prove the stated acceptance criteria. Give a verdict on that plan version.
- For a PR, confirm the exact candidate and target base. Read the complete diff, follow affected entry points, and check the contracts the change touches. Verify the relevant tests and evidence on that revision, including applicable rejection, limits, compatibility, and cleanup. Check that user-visible changes updated the customer docs and that their commands and screenshots come from the candidate, and that unreleased behavior is marked. Report checks you could not verify.

For user-facing UI, UX, theme, typography, layout, onboarding, or customer website changes, also follow the review stage of [seyal-ui-design](../seyal-ui-design/SKILL.md). Independently inspect available before/after renders and compare against the approved contract and real interactions. Identify missing capture evidence or unjustified design changes; don't accept a compile-only visual claim or treat an offscreen capture as a verified live window. Keep review read-only and report any hardware or account limitations.

For issue lifecycle review, verify the issue link, ownership or documented assignment limitation, and acceptance evidence for each issue the PR proposes to close. Check that partial work is referenced and remaining criteria are recorded. Verify `docs/status.md` reflects changed product status. Flag unsupported closure claims and missing evidence before merge. After merge, maintainers reconcile linked and related issues potentially satisfied by the change against the merged revision and record remaining work. At milestone close, check open issues against current main and tests to catch work completed in other PRs.

Lead with actionable findings in severity order. For each finding, give a location, the triggering condition, and its impact. State the reviewed revision and whether it is ready for the maintainer's decision or needs changes or evidence. On a revised candidate, recheck affected behavior and evidence.
