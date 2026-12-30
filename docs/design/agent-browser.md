# Agent browser (design note)

Requirement: BROWSER-001..008 (new rows in the backlog). Owner intent: people rarely browse inside a
terminal, so the browser exists **for the agent**. It must be easy for a model to understand, give it
enough signal to decide well, and talk both ways: agent → browser (drive it) and browser → agent (the
page, the console, network failures and the human can reach the agent).

## Existing agent-facing browser tooling (researched 2026-12)

| Product | Engine | How agents drive it |
|---|---|---|
| agent-browser | Chrome for Testing over CDP, background daemon per session | `snapshot -i` → `- link "Learn more" [ref=e1]`, then `click @e1`; refs valid for one snapshot; clicks fail loudly when covered/hidden |
| playwright-mcp | Playwright | accessibility snapshot by default, opt-in vision (coordinates) mode; warns that tree + tool schemas cost tokens |
| chrome-devtools-mcp | Chrome via Puppeteer, dedicated profile | snapshot, click/fill, console and network listing, screenshots, traces |

The consistent lesson: models act reliably on a **compact accessibility snapshot with stable short
refs**, not on screenshots or raw DOM. Screenshots stay available for visual checks.

## Options

1. **Embedded web view in Term** (platform web view, or a Chromium build). Gives the human a pane, but
   ties the feature to the GUI client (Core must not depend on GUI), a web view has no headless mode,
   no agent API, and a Chromium fork is a large maintenance burden. Rejected as the base layer.
2. **Ship/require a bundled automation stack** (Node + Playwright). Large runtime dependency, a second
   process model, and not pure Rust. Rejected.
3. **Core drives a system Chromium-family browser over CDP.** Headless by default, headed on request
   (a real browser window the human can watch and use). Works for every client (CLI, MCP, Term, remote).
   Chosen.

Transport: `--remote-debugging-pipe` (CDP on fds 3/4, NUL-separated JSON), the transport Playwright
uses by default. Versus `--remote-debugging-port` it opens **no TCP port** (no other local process can
attach to the agent's browser) and needs **no WebSocket dependency**. Verified here against Chromium
158 (`Browser.getVersion`, `Target.attachToTarget{flatten}`, `Accessibility.getFullAXTree`).
WebDriver BiDi (Firefox) is the future second backend; it fits behind the same actions.

## Design

The engine is its own crate, `seyal-browser` (depends only on `libc`, `rustix` and `serde_json`, no other
Seyal crate, builds and tests alone; checked by `scripts/check-independence.sh` and
`scripts/check-boundaries.py`). Core adds only what is Core's in `crates/seyal-core/src/browser.rs`. A
separate crate keeps the browser movable and testable apart from the runtime, and makes the line
explicit: the engine decides nothing about callers, scopes or settings.

`crates/seyal-browser/src/`:

- `discover.rs` — which executable: setting `browser.executable`, env `SEYAL_BROWSER`, then a
  documented default candidate list (data, not code paths) searched on PATH and standard install
  locations. Nothing found → `browser_unavailable` with the list it tried and how to set it.
- `cdp.rs` — pipe transport: one reader thread, request/response by id with deadlines, events to a
  handler. Messages capped (64 MiB); malformed input closes the connection, never panics.
- `launch.rs` — process: private temporary profile under Core's state dir (owner-only, removed on
  close), background networking/updates off, `--no-sandbox` only when running as root (reported as
  `sandbox:false`), clean `Browser.close` then kill on close/shutdown.
- `snapshot.rs` — pure: AX tree → indented text lines `- button "Save" [ref=e3]`, ignored/generic
  nodes collapsed, interactive-only mode, line cap with a truncation note. Refs map to backend DOM node
  ids and belong to one snapshot generation; a stale ref is an error that says to snapshot again.
- `page.rs` — per browser: bounded rings for console messages, page errors, failed network requests,
  dialogs and page/human messages, each with a sequence number so an agent can ask "what is new since".
- `util.rs` — poison-tolerant locks, base64, owner-only files (kept local so the crate needs no
  Seyal dependency).

`crates/seyal-core/src/browser.rs` — action specs, dispatch, settings, instance cap, pane ownership gate,
and Core events.

### Agent → browser (typed actions; CLI and MCP derive from them)

`browser.open {url?, headed?}` · `browser.navigate {browser, url}` · `browser.snapshot {browser,
interactive?}` · `browser.click {browser, ref}` · `browser.fill {browser, ref, text, submit?}` ·
`browser.press {browser, key}` · `browser.wait {browser, text?|ref?, timeout_ms?}` ·
`browser.screenshot {browser}` (PNG file in the private dir, path returned) · `browser.eval {browser,
expression}` · `browser.list` · `browser.close {browser}`.

`timeout_ms` (default 30 s, at most 120 s) on `browser.open {url}` and `browser.navigate {url}` is how long
the load may take once the server has answered. The answer itself may take `timeout_ms`, and never less than
15 s. The call ends within the larger of `timeout_ms` and 15 s, plus at most a second to read where the page is.
A load reported as timed out is stopped.

Every input action returns the **consequence**, so the model does not need a second call to learn what
happened: `{url, title, navigated, new: {console_errors, page_errors, failed_requests, dialogs}}`.
Clicks use real input events at the element centre after scrolling it into view, and fail with a reason
(not visible / zero size / covered) instead of reporting success.

### Browser → agent

- `Runtime.addBinding("__seyal")` exposes `window.seyal.send(value)` to pages: a dev page, test
  harness or app under development can tell the agent things directly.
- **Human → agent**: `browser.pick {browser, prompt?}` (headed) shows a hover outline; the element the
  person clicks comes back as `{ref, role, name, text, selector}` — "this button is wrong" without
  describing it in words.
- `browser.events {browser, after?, wait_ms?}` returns everything new (console errors, page errors,
  failed requests, dialogs, messages, picks) and can block until something arrives; the same items are
  Core events (`browser.*`) for Term, plugins and notifications.
- JavaScript dialogs are dismissed (never left hanging) and reported.

### Security

Page content is untrusted: results mark page-derived text `untrusted:true`; no page text is ever typed
into a PTY. Navigation schemes default to `http`, `https`, `about`, `data` (setting
`browser.allowed_schemes`). Browsers are owned by the pane that opened them: a pane-token agent can
drive only its own (gate like `spawn_gate`), so agents cannot read each other's sessions/cookies.
The scheme check covers only the address an agent types: a page's own redirects and sub-requests
follow the browser's rules, and there is no host policy (no blocking of local addresses, no
rebinding protection), so give `browser.*` only to callers you would let browse. Pages, titles and
URLs a page chooses carry `untrusted:true`; a pick counts only for a real (trusted) click, and every
download is refused. Events from a page are rate-limited (a burst, then a steady rate, with one
`browser.suppressed` event counting what was held back; `browser.events` keeps them). A browser that
dies, or whose pane closes, is closed within seconds and frees its slot; profiles left by a dead
daemon are removed at the first open. `browser.extra_args` may not move the profile, open a debugging
port or load extensions (`--user-data-dir`, `--remote-debugging-*`, `--load-extension`,
`--disable-web-security`, ...), and `sandbox` in a reply is read from the final flags, so
`--no-sandbox` shows as `sandbox:false`. The browser starts without the daemon socket or any token in
its environment.
Profiles are throwaway; persistent signed-in profiles are a later, `control`-scope opt-in. Instances
capped by `browser.max_instances`.

### Term (later slice)

A browser pane renders `Page.startScreencast` frames through the existing image pipeline and forwards
input; the headed real-browser window covers human use until then.

## Verification plan

Hermetic tests against a real Chromium when one is discovered (self-skip with a printed reason
otherwise): `data:` pages for snapshot/click/fill/console/binding/dialog; ownership denial for a
second pane token; pure unit tests for snapshot formatting and discovery order.
