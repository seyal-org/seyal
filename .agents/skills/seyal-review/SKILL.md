---
name: seyal-review
description: Independently review a Seyal PR or commit against its requirements and test evidence, or challenge a proposed implementation plan before coding.
---

# Review Seyal work

Read [AGENTS.md](../../../AGENTS.md), the applicable requirements and decisions, and [engineering checks](../../../docs/engineering.md). Keep the checkout read-only during review.

- For a plan, identify the plan version and check scope, architecture, feasibility, failure and recovery paths, and whether the checks prove the stated acceptance criteria. Give a verdict on that plan version.
- For a PR, confirm the exact candidate and target base. Read the complete diff, follow affected entry points, and check the contracts the change touches. Verify the relevant tests and evidence on that revision, including applicable rejection, limits, compatibility, and cleanup. Report checks you could not verify.

Lead with actionable findings in severity order. For each finding, give a location, the triggering condition, and its impact. State the reviewed revision and whether it is ready for the maintainer's decision or needs changes or evidence. On a revised candidate, recheck affected behavior and evidence.
