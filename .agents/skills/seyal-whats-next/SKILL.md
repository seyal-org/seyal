---
name: seyal-whats-next
description: Pick the next actionable Seyal item from the GitHub issues and repository backlog. Use for next-task recommendations, scoped shortlists, or finding work already assigned to you.
---

# Pick the next Seyal item

1. Read [AGENTS.md](../../../AGENTS.md). Confirm the GitHub repo from the checkout. Use the requested milestone, area, or size when given. Otherwise use current sequencing from the roadmap, milestone trackers, [product status](../../../docs/status.md), and [feature backlog](../../../terminal_feature_backlog.csv).
2. Read the open issues and PRs, including drafts, with pagination. For example, with GitHub CLI use `gh api --paginate 'repos/{owner}/{repo}/issues?state=open&per_page=100'` and `gh api --paginate 'repos/{owner}/{repo}/pulls?state=open&per_page=100'`. The issues endpoint also returns PRs, which have a `pull_request` field. Use issue bodies, comments, native dependencies, linked PRs, and the worktree list to check prerequisites, ownership, and overlapping scope for plausible candidates. A missing assignment alone does not establish availability.
3. Recommend open, bounded work with a clear outcome, testable acceptance, and satisfied prerequisites. Exclude parent trackers, deferred or blocked work, items already covered by a PR or active worktree, and issues assigned to someone else. For a request to resume work, verify the requesting user's assignment or handoff and identify any current branch or PR. Read the relevant backlog entries and shipped status to avoid duplicating implemented work. Surface an unresolved decision as a blocker or a research task when the issue explicitly calls for research.
4. Rank eligible items by documented sequencing and priority, then by how many verified downstream items completing them would unblock, then by known scope size. Use issue number for otherwise equal items. Leave missing priority or size unknown. If a query fails or evidence conflicts, say what is unverified and keep affected recommendations provisional.

Lead with one recommended issue and up to two alternatives when useful. Give the issue link, backlog ID where applicable, why it is ready, and the first step or acceptance check. If nothing qualifies, name the smallest unblocker. Keep selection read-only. The user chooses whether to proceed with planning or implementation.
