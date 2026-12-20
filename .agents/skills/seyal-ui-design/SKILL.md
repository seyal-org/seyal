---
name: seyal-ui-design
description: Apply Seyal's approved native terminal design and customer-experience standards when planning, implementing, or reviewing UI, UX, theme, typography, workspace navigation, process awareness, onboarding or customer website changes. Require rendered evidence and preserve terminal correctness.
---

# Seyal product design

This skill is project-specific. General design skills installed by a developer may help with critique and craft; they do not replace this contract. Do not install new dependencies or skills just to run this workflow. It applies to desktop UI and customer-facing website work; do not run website/browser assumptions against the native Rust client.

## 1. Ground the work

- Read [AGENTS.md](../../../AGENTS.md), the selected issue/PR and the applicable stage skill ([plan](../seyal-plan/SKILL.md), [implement](../seyal-implement/SKILL.md), [review](../seyal-review/SKILL.md)). Preserve owner decisions, branch/review controls and all existing engineering and security requirements.
- Desktop: the [approved workspace UI](../../../docs/design/approved-workspace-ui.md) is the current visual contract including four documented appearance palettes, logical measurements, header density and existing controls. Read [panels](../../../docs/panels.md), [configuration](../../../docs/config.md), [keyboard behavior](../../../docs/term-keys.md), [accessibility](../../../docs/accessibility.md) and affected code/settings as needed. If older inspiration notes disagree, use the current approved contract; if requirements conflict, ask the owner rather than silently resolving them. The document refers to owner-supplied attachments; if the original images are not available, say so and use its documented measurements, not invented replacements.
- Website: [customer docs build instructions](../../../website/README.md), current sources under `website/src/content/docs/`, and [status](../../../docs/status.md) for evidence-backed product claims. Retain usable documentation navigation and improve real customer journeys. Do not market planned, partial or unverified behavior as shipped.
- Distinguish approved design, current implementation, measured evidence and proposed change. Existing screenshots in [docs/screens](../../../docs/screens/README.md) are renderer examples, not automatically approved target images. Never use third-party product screenshots/assets as a visual target or add private research to tracked files.
- Identify the user's job, the smallest necessary visible information, affected interaction states, existing settings/actions, and explicit non-goals. Read existing UI theme/style definitions rather than inventing parallel tokens. Reuse canonical settings, state and typed actions; no hardcoded paths, tools, or environment assumptions.

## 2. Design within the approved experience

- Terminal first: preserve the working area, independent pane scrollback, resize hit targets, tiled split behavior, keyboard access, stable identities and existing tab/pane control placement. Never add a decorative dashboard, unnecessary labels, fixed small tab caps, or an infinite canvas of terminal panes.
- Native chrome: consistent logical-point spacing, typography, alignment, focus, hover, selection and touch/pointer targets. Use the approved sizing/tokens and existing rendering pipeline. Verify color and text at 1x/2x and both light/dark defaults. Do not alter glyph coverage or PTY/VT behavior merely for a visual effect. Keep terminal ANSI palette separate from chrome; preserve intentional explicit application colors.
- Workspace swatches are identity; follow the contract for where they appear, and the [design system](../../../docs/design/design-system.md) for the approved target (workspace orb and tint, accent focus ring). Activity status is a separate semantic signal: only show states supported by trustworthy metadata, distinguish inferred/unknown/stale from reported, and use labels or accessible equivalents so color is never the sole signal. Do not turn an executable name, quiet screen, or SSH transport into an unverified remote/agent lifecycle claim.
- Preserve expandable workspace/tab/pane navigation, configured visibility/density, meaningful labels and reachable controls even with long paths, many tabs and narrow windows. A tab with heterogeneous panes must not assert a single directory. Show optional pane name/path/foreground process in approved header layouts; expose full metadata through existing appropriate surfaces without crowding the working area.
- Preferences must remain validated and user-controlled. Use existing config and action contracts; no arbitrary executable UI, automatic shell commands, secret access or agent-driven authority expansion. Respect manual overrides and the user's existing live sessions.
- Accessibility: keyboard focus and return path, descriptive labels, non-color alternatives, contrast, text scale, screen-reader tree and reduced motion. Real assistive-technology qualification is required before claiming it. An unavailable state must be visible and truthful, rather than a fake placeholder.
- Performance: no blocking work or unbounded sampling on the input/render thread, no gratuitous continuous redraw/animation, no unnecessary dependencies, preserve Core/Term boundaries and scoped ownership. Test affected load and latency with [performance qualification](../../../docs/performance.md); do not equate draw time with input-to-visible latency.

## 3. Stage-specific workflow

### Plan (before editing)
1. Identify the approved contract and implementation paths, what will change and what must stay unchanged. Inspect the current rendered state where feasible; capture a comparable before image using the same size, theme, DPI, fonts, fixtures and settings intended for the after image.
2. Explain the concrete usability problem and smallest coherent change; map relevant states (default, selected, keyboard focus, hover, disabled, busy, failure, stale/unknown and narrow/overflow) to the chosen behavior. Choose only applicable states, document others as not applicable. For substantial visual departures supply an original proposed mockup or annotated layout and obtain owner approval before implementation.
3. Define exact capture scenes, interactions, accessibility checks and performance risks. If hardware or approved visuals are unavailable, state the blocker and plan the remaining checks; avoid pretending a proposed mockup is implemented.

### Implement (authorized work only)
1. Work in isolated test state, preserve running application sessions. Use the canonical settings/renderer/typed actions and existing scene harness. Do not alter approved references simply to make comparisons pass. Add or adjust a focused deterministic scene when existing scenes cannot cover the changed state; prefer existing test and build tooling.
2. Build with the repository's [engineering checks](../../../docs/engineering.md). Run appropriate scene commands from [docs/screens/README.md](../../../docs/screens/README.md) (including light theme, HiDPI, relevant interaction scripts, and font scene as applicable). Write new captures to scratch paths, not approved baseline files. For native window behavior, capture the isolated running client through documented `ui.screenshot` / `seyal_ui_screenshot` on the intended supported hardware; never operate or capture a user's unrelated active sessions or private terminal contents. These captures contain the last submitted GPU frame, not every OS overlay or proof of visible latency. Use additional live observation where the affected surface requires it.
3. For customer web UI, run the documented production build and preview, inspect actual browser rendering at desktop/tablet/mobile sizes and light/dark themes, exercise affected search/navigation and check actual links/assets/examples. A browser screenshot does not qualify the native terminal.
4. Inspect before/after images at matched scale, relevant crops at native pixels (text strokes, divider seams, focus markers, icon bounds, labels and control hit targets), check layout at compact/large sizes and actual interactions. For broad workspace changes use the documented density modes and scale scenario; for focused changes use affected fixtures. Correct visual and behavior defects before handoff; repeat checks on the final candidate.
5. Run relevant unit/integration, live accessibility/interaction and performance tests. If only offscreen or software renderer evidence is available, label it precisely; native presentation, hardware adapter, screen reader, authenticated agent and latency claims require their own evidence.

### Review (independent, read-only)
Compare exact candidate/base and evidence with the approved contract, issue scope and before capture. Inspect images, not just paths or prose. Verify that screenshots represent the actual candidate, that affected actions work and that evidence is adequate for the claims. Report actionable findings by severity and unsupported or skipped coverage. Do not change the review checkout or refresh baselines to mask differences. When a visual change needs missing native evidence, keep it unqualified and request that evidence or a scoped owner decision; do not waive security, performance, accessibility or behavioral gates.

## 4. Evidence for the PR or issue

Record:
- exact base/candidate revision, changed surfaces and settings, contract/issue, expected outcome;
- sanitized before/after screenshots or recordings and fixture/command, viewport, device scale, theme, fonts, platform and renderer; note offscreen versus live and OS chrome limitations;
- observed results for applicable interaction, keyboard, accessibility and performance checks, including failures, skipped/not-run and unverified coverage;
- any visual departure, owner approval and remaining issues; don't close broad work merely because a smaller alpha slice passes.

Reference existing requirements rather than adding duplicate feature lists or extra epics. The current alpha gate lives in #2 and design work in #142; read them before expanding scope. Do not publish customer or third-party product details, sensitive work context or old terminal history. No new skill/framework is required beyond this shared design workflow.
