# AGENTS.md — mandatory instructions

Seyal: headless-first execution workspace + native GPU terminal. Rust monorepo.
Requirements source of truth: `terminal_prd_and_adrs.md`, `terminal_feature_backlog.csv` (keep IDs stable).
Use the issue and PR for evidence. Update `docs/status.md` only when product status changes.

## Architecture
- `crates/seyal-core/` (headless runtime) and `crates/seyal-term/` (GPU client) are independent future repos: own manifest, tests, assets, docs.
- Core never depends on Term, GUI or GPU crates. Term never touches Core internals/storage; use the versioned client interface.
- Keep the embedded adapter and service client on one contract. F05 and F06 define the protocol and client split. Protect the service-only build from runtime dependencies.
- Agent-native (ADR-0002): every feature is a typed action in Core's registry; CLI, MCP, protocol and Term UI derive from it. No UI-only behavior. Protocol is transport-agnostic, resumable, state-based (no pixels) so mobile/remote clients fit later.
- Modules and bins over new crates. No speculative SDK/web/mobile/plugin packages. Stack (ADR-0001): wgpu + winit custom cell renderer + libghostty-vt. GPUI is not used.

## Rules
- The backlog/PRD feature list and the reference products are INSPIRATION, not a spec to copy: Seyal designs each feature natively and coherently (another product is the UI reference for native feel: tabs, splits, floating panes, popover action palette; never copy its code or assets). Prefer a smaller, polished surface over checklist parity.
- No hardcoded assumptions about the user's environment (tool names, wrapper commands, fonts, shells, paths, themes, key bindings): every such list is data — a documented default plus a setting or manifest the user can extend or override, discovered from the system where possible (installed fonts, PATH, Ghostty config). Public users run different tools than the author.
- Keep ordinary decisions in the PR. Write a short design note only for consequential changes to authority, compatibility or recovery. Preserve existing behavior or explain intentional changes.
- Preserve real PTY behavior; terminal output, escapes, plugins, remote input are untrusted.
- Safe Rust; document `unsafe` invariants. Bounded buffers, explicit errors, clean shutdown. Minimal deps; check licenses. No mocks/placeholders in production code.
- Do not copy proprietary another product code/assets. Respect licenses.
- Performance target: competitive with Ghostty, another product, another product, Kitty on the same hardware; measure, don't assume.
- Pure Rust: no Swift/Objective-C source. Platform APIs only via Rust crates (wgpu, winit, objc2 bindings).
- Never name other products (competitors, reference projects) in source code, comments, identifiers, config keys, UI strings or tests. Only docs/ADRs may. The `libghostty-vt` dependency name is the sole exception.
- Animation: renderer-driven, GPU-interpolated, only while active (idle = zero frames), honors reduced-motion setting, never delays PTY I/O or input.
- Never claim GPU qualification without a hardware adapter; record the blocker and continue.
- No credentials or personal data in tracked files.
- Keep domain state private and give each resource one owner. Check dependencies before adding abstractions.

## Delivery

Use the applicable contributor skill for [choosing work](.agents/skills/seyal-whats-next/SKILL.md), [planning](.agents/skills/seyal-plan/SKILL.md), [implementation](.agents/skills/seyal-implement/SKILL.md), or [independent review](.agents/skills/seyal-review/SKILL.md). Open the linked file directly if the client does not discover it.

Follow [engineering checks](docs/engineering.md) for every PR and [performance qualification](docs/performance.md) at each milestone end. Run checks with isolated test state and leave running application sessions alone.

Open focused PRs against the repository’s default branch. Include local test evidence and an independent review of the proposed revision. Respect branch protections. Maintainers control merges, release signing, and repository administration.
