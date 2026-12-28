# Contributing to Seyal

Thanks for helping improve Seyal. Contributions can include bug reports, documentation, tests, and code.

## Find a task

Search [open issues](https://github.com/seyal-org/seyal/issues) before starting. The issue is the source of truth for a requirement and its acceptance criteria. Comment on the issue if the expected behavior or scope is unclear. For ambiguous or high-risk work, use the existing issue for a short asynchronous discussion of scope, behavior to preserve, and acceptance checks. Record material decisions there before implementation. Straightforward fixes can stay lightweight.

For a new bug or proposal, open an issue with the problem, the observable result you want, and the platform or version involved.

Read [AGENTS.md](AGENTS.md) for the repository rules and the applicable contributor skill under [`.agents/skills/`](.agents/skills/). The [project status](docs/status.md) distinguishes implemented work from planned work.

## Make a change

Use a focused branch and pull request. Keep user-facing docs in step with any behavior a person can see, run, configure, or rely on.

For Rust changes, start with the setup and checks documented in [engineering checks](docs/engineering.md):

```sh
make setup
make check
make test
```

For documentation changes, run `make docs-check`. Follow the additional checks in [engineering checks](docs/engineering.md) for the files you changed. Tests should use isolated state and must not alter running Seyal sessions. Never include credentials, personal information, or private terminal output in commits or screenshots.

## Open a pull request

Link the issue and explain what changed, why, and how you checked it. Include the exact tested commit, command results, limitations, and an independent review. The [pull request template](.github/pull_request_template.md) lists the evidence reviewers need. You may add an actionable lesson or follow-up in the PR template for milestone review. If AI usage estimates are useful and attributable to this change, you may include them with the basis and uncertainty, omitting private data. AI use and reporting are optional. Link fully completed issues with `Closes #NUMBER` and partial work with `Refs #NUMBER`, noting what remains. Assign the issue to the agreed developer when you have permission. If you cannot assign it, mention the intended owner on the issue or ask a maintainer for help. Maintainers handle merges, issue reconciliation and releases.

Seyal is licensed under [Apache 2.0](LICENSE). Report security issues privately using [SECURITY.md](SECURITY.md).
