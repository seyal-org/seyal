# AGENTS.md — mandatory instructions

Seyal: headless-first execution workspace + native GPU terminal. Rust monorepo.
Requirements source of truth: the GitHub issues (requirement ID in the title, for example `AGT-052: ...`; keep IDs stable). Requirements already complete are recorded in `docs/status.md`. The retired PRD and CSV backlog remain in git history.
Use the issue and PR for evidence. Update `docs/status.md` only when product status changes.

## Architecture
- `crates/seyal-core/` (headless runtime) and `crates/seyal-term/` (GPU client) are independent future repos: own manifest, tests, assets, docs.
- Core never depends on Term, GUI or GPU crates. Term never touches Core internals/storage; use the versioned client interface.
- Keep the embedded adapter and service client on one contract. F05 and F06 define the protocol and client split. Protect the service-only build from runtime dependencies.
- Agent-native (ADR-0002): every feature is a typed action in Core's registry; CLI, MCP, protocol and Term UI derive from it. No UI-only behavior. Protocol is transport-agnostic, resumable, state-based (no pixels) so mobile/remote clients fit later.
- Modules and bins over new crates. No speculative SDK/web/mobile/plugin packages. Stack (ADR-0001): wgpu + winit custom cell renderer + libghostty-vt. GPUI is not used.

## Rules
- Build an original, coherent native terminal experience. Prioritize real customer workflows and the approved Seyal design over feature count; do not copy another product's interface, code, assets or branding. Keep external product research private. Translate useful lessons into original requirements and verifiable outcomes.
- No hardcoded assumptions about the user's environment (tool names, wrapper commands, fonts, shells, paths, themes, key bindings): every such list is data — a documented default plus a setting or manifest the user can extend or override, discovered from the system where possible (installed fonts, PATH, Ghostty config). Public users run different tools than the author.
- Keep ordinary decisions in the PR. Write a short design note only for consequential changes to authority, compatibility or recovery. Preserve existing behavior or explain intentional changes.
- Preserve real PTY behavior; terminal output, escapes, plugins, remote input are untrusted.
- Safe Rust; document `unsafe` invariants. Bounded buffers, explicit errors, clean shutdown. Minimal deps; check licenses. No mocks/placeholders in production code.
- Respect third-party licenses and asset provenance. Only use original or authorized design assets.
- Performance target: excellent native responsiveness and resource use on matched hardware; measure against the qualified baseline and privately chosen independent benchmarks, don't assume.
- Pure Rust: no Swift/Objective-C source. Platform APIs only via Rust crates (wgpu, winit, objc2 bindings).
- Do not mention competing or reference products in new tracked design guidance, source code, comments, identifiers, config keys, UI strings, tests, or public issues/PRs. Existing technical dependency names, protocol names and genuine supported integrations remain valid where necessary; do not misrepresent them. Preserve historical evidence rather than silently rewriting it.
- Animation: renderer-driven, GPU-interpolated, only while active (idle = zero frames), honors reduced-motion setting, never delays PTY I/O or input.
- Never claim GPU qualification without a hardware adapter; record the blocker and continue.
- No credentials or personal data in tracked files.
- Keep domain state private and give each resource one owner. Check dependencies before adding abstractions.

## Product design and visual quality

For user-facing UI, UX, theme, typography, layout, onboarding, or customer website work, use the [Seyal UI design skill](.agents/skills/seyal-ui-design/SKILL.md) in planning, implementation and review. The [approved workspace design](docs/design/approved-workspace-ui.md) is the current visual contract for desktop chrome; read the relevant behavior and settings docs and inspect current implementation before proposing changes. External design skills are optional supplemental craft guidance, not product requirements. Do not invent a new visual direction or override approved controls, architecture, safety, terminal behavior, or performance to satisfy generic aesthetic advice. Obtain owner approval for material design departures.

Review actual rendered evidence with matching dimensions and fixture; use [native scenes and live captures](docs/screens/README.md) for the terminal or actual production build and browser captures for the website. Record before/after screenshots, interaction checks, exact candidate, limitations and skips; do not claim visual, accessibility, hardware or live-agent qualification from code review or screenshots alone. Never refresh reference images to hide defects. Keep test state isolated and screenshot samples synthetic or explicitly authorized and redacted.

## Delivery

Use the applicable contributor skill for [choosing work](.agents/skills/seyal-whats-next/SKILL.md), [planning](.agents/skills/seyal-plan/SKILL.md), [implementation](.agents/skills/seyal-implement/SKILL.md), or [independent review](.agents/skills/seyal-review/SKILL.md). Open the linked file directly if the client does not discover it.

Documentation is part of acceptance (customer docs under `website/`; `docs/status.md` is separate): a change that alters what a user sees, runs, configures or can rely on is not done until the customer docs match it, verified against the candidate (see [customer documentation](docs/engineering.md#customer-documentation)). Follow [engineering checks](docs/engineering.md) for every PR and [performance qualification](docs/performance.md) at each milestone end. Run checks with isolated test state and leave running application sessions alone.

Open focused PRs against the repository’s default branch for unrelated independent work. Use native GitHub stacked PRs (`gh stack` when available) for dependent, independently reviewable layers or compatible related PRs where grouped delivery is useful. Absence of Git conflicts alone is not evidence of functional compatibility; check integration behavior before stacking. Keep a small, explicit linear chain rooted at the default branch; each layer targets the preceding branch, links its own issue or requirement, and records any actual prerequisites and the stack order. Use isolated worktrees and coordinate branch ownership before rebasing. Do not manufacture dependencies between unrelated fixes or turn an existing queued PR into a stack just to batch merges. If native stacking is unavailable, use ordinary focused PRs and merge dependent changes in order through the normal queue.

Each layer must satisfy its own acceptance criteria and follow the same verification standards as a standalone PR, including exact-revision local test evidence, independent review and applicable [engineering checks](docs/engineering.md). Apply the `macos` label where required by that guidance. Recheck changed diffs, base and head after restacking or rebasing; rerun affected checks and review. Enqueue contiguous ready layers through GitHub's native stack-aware merge queue in dependency order only after every included layer meets its requirements. Keep all existing required status checks (`hygiene`, `ci-gate`), applicable macOS checks, combined-state merge-group validation, branch protections and release qualification intact. Never bypass checks or reviews, treat a skipped or failed required check as passing, or assume stacking combines CI builds.

Respect branch protections. Maintainers control merges, release signing, and repository administration.
