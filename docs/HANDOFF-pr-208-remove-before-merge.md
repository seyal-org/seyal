# TEMPORARY: handoff for PR #208. Delete this file before merging.

This file exists only to hand the PR to the next developer. It is not documentation. Remove it in the last commit (`git rm docs/HANDOFF-pr-208-remove-before-merge.md`) and confirm `git diff origin/main...HEAD --stat` no longer lists it.

## What the PR contains

Provider-neutral multi-agent work (#7, #88, #89, #92, #94) proved on stand-in agents: the conformance matrix, manifest-defined agents (`command`, `resume_args`), table-driven hook installer and MCP registration, `agent.await`, scenario tests, and customer docs. The PR description lists the details and the local evidence. See also `docs/agent-conformance.md`.

## To make it mergeable

1. **Independent review at the exact head.** The repo requires one (`AGENTS.md`, `docs/engineering.md`). Use the `seyal-review` skill or another person who did not write it. Review the pinned commit, resolve findings, retest, and have changed parts reviewed again. Recheck head and base before merging.
2. **Green CI on the final head.** Required: `hygiene`, `test (macos-15)`, `docs`, `security / supply-chain`. If main moves, merge it in (no rebase or force-push) and rerun.
3. **Re-run the local gates on your machine** (this is the evidence the PR body quotes):
   - `make check` and `make docs-check`
   - `scripts/test.sh --locked -p seyal-core --test agent_conformance --test agent_orchestration --test agent_lifecycle --test agent_wait --test more --test authz --test payload_census --test architecture --test limits`
   - On macOS use the Zig shim recipe: `PATH="$HOME/.cache/seyal-zig-sdk/shim:$PATH" sh crates/seyal-core/scripts/with-zig.sh sh -c "cd $PWD && <command>"`.
4. **Triage three failures seen in `make test`. None come from this PR, but a reviewer will ask.**
   - `agents_ext::discovery_never_trusts_names_and_keeps_identity_when_suspended`: fails identically on `27cb36ed`, before this PR (macOS). File an issue, or fix it separately.
   - `f19_hardening::ci_pins_cargo_audit_and_the_linux_fd_receive_closes_on_exec_atomically`: reads `.github/workflows/ci.yml`; neither this PR nor `origin/main` has the pinned line the test wants.
   - `session::tests::heavy_output_is_bounded_and_drop_cleans_up` (50 MB flood): failed once in a loaded 17-minute run. Rerun it alone; if it passes, record it as load-related, if not, find the cause.
5. **Keep the claims honest.** Every live row in `docs/agent-conformance.md` is "blocked", and the PR says so. Do not change a row to a pass from stand-in results. A skipped test is not a pass.
6. **Remove this file.**

## Optional before merge (the PR is valid without these)

- Run `code-review` or `seyal-review` on the diff for correctness bugs in `agents/handover.rs` (`task_status`, `x_await`) and `agents/spawn.rs` (the `agent.await` guard).
- Check `docs/agent-conformance.md` and the website pages read correctly after the merge with main.

## Not in this PR (follow-up work, in this order)

1. `agent.task` and persisted tasks: `after` dependencies, `thread` follow-ups, `verify`, `deadline_secs`, subtree cancel (`docs/design/agent-orchestration.md`, `docs/tasks/agents-orch.md`).
2. Profiles, run store and ACP driver (`docs/tasks/agents-profiles.md`, `agents-runs.md`, `agents-acp.md`).
3. Bob profile (`docs/tasks/agents-bob.md`). It needs real recorded screens, hooks and ACP transcripts from a signed-in Bob Shell 2.1.0 or later; nothing may be guessed.
4. A shared scriptable fake agent for tests, replacing the copy-pasted `sh -c` stand-ins.
5. Term start hint (`crates/seyal-term/src/agent_ui.rs`) from `integration.inventory` instead of a fixed string.
6. Remaining help and settings text that names claude and codex as examples.

## Live qualification (needs approvals; not done)

- **Accounts:** none has been used. Gemini CLI, OpenCode, Copilot CLI and Bob Shell are installed but signed out in the Lima VM `agent`. Sign in yourself; accept Bob's license yourself. Do not store credentials in the repo.
- **Cost:** try the free tiers and a fake model server first. Start Bob's 30-day trial last.
- **Record per provider:** version, platform, detection, lifecycle, prompting, cancellation, approval, orchestration, recovery, each as its own row, with fixtures kept apart from real-client results.
- **SSH and Kubernetes (#146, #147, #33):** real sshd, jump hosts, forwarding, reconnect, remote TUIs, `kind` workflows. These need Docker and a cluster and your approval. They are separate from the agent work.
- **Native app:** local, SSH and mixed-agent sessions in the built app, with rendered evidence, per `AGENTS.md`.
