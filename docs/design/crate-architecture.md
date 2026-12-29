# Crate architecture and structural improvements — plan

**Status:** historical structural plan, read against the current baseline.** Its earlier recommendations are not a blanket current mandate. The accepted ownership and physical-extraction decision is [ADR-0005](../adr/0005-agents-crate.md): Teamwork is an existing pack, domain code remains in modules, and any standalone crate extraction is evidence-gated under #86. The current package graph and audit are in [orchestration completion](agent-orchestration-completion.md#architecture-diagrams--audited-packaging-and-intended-runtime-boundaries).
**Read on:** `core/packs` at `f15e24b2e` (worktree `worktrees/core-packs`), 2026-12-23.
**Number labels:** **[M]** measured for this note, **[R]** reported by the owner and not re-measured, **[E]** estimate.
**Not measured:** no build, clippy or test was timed. Machine load was 50 to 57 throughout (limit 20), so every time figure is [R] or [E]. Phase 0 exists to replace them.

## 0. Answer in brief

1. Build time, disk use and merge conflicts have three different causes. Only one of them is helped by crates.
2. Disk and link time come from 148 integration-test binaries. Conflicts come from parallel per-action lists in central files. Both are fixed without a new crate, and both should come first.
3. More crates are justified, but fewer than "one per everything", and later. Pack code today is `impl Runtime` methods behind thin shims; it cannot leave the crate until packs stop naming `Runtime`.
4. The current pack-module refactor continues first. One amendment: stop passing `&Arc<Runtime>` to hooks now, while five packs use them.

## 1. Diagnosis

### 1.1 Shape of the code [M]

| Crate | Source files | Source lines | Integration-test files | Test lines |
|---|---|---|---|---|
| `seyal-core` | 255 | 111,790 | 148 top-level (158 with helpers) | 82,462 |
| `seyal-term` | 195 | 99,746 | 16 | 3,375 |
| `seyal-protocol` | 8 | 2,472 | 2 | 566 |
| `seyal-client` | 9 | 1,622 | 1 | 533 |
| `seyal-browser` | 9 | 2,301 | 0 | 0 |

`seyal-core` by ownership domain (`crates/seyal-core/ownership.txt`) [M]:

| Domain | Lines | Files | Files naming `Runtime` |
|---|---|---|---|
| workspace | 21,959 | 45 | 24 |
| agents | 20,648 | 29 | 20 |
| kernel (`runtime/`, schema, packs) | 11,584 | 37 | 23 |
| security | 10,677 | 18 | 13 |
| terminal | 10,157 | 29 | 5 |
| work | 9,088 | 18 | 8 |
| adapters | 5,108 | 16 | 5 |
| remote | 4,937 | 16 | 8 |
| execution | 4,249 | 8 | 5 |
| persistence | 3,952 | 8 | 6 |
| platform | 3,590 | 20 | 1 |
| plugins | 3,001 | 5 | 5 |
| events | 2,840 | 6 | 5 |

### 1.2 What costs build time and disk

| Finding | Evidence | Label |
|---|---|---|
| One crate holds 112k lines; any edit invalidates the lib, the lib-test build and every dependent test binary | Table above | M |
| 148 integration-test files each compile to their own binary and link the whole runtime | `ls crates/seyal-core/tests/*.rs` | M |
| Those binaries are the disk problem: 157 executables under `target/debug/build/seyal-core` total 7.4 GB, about 60 to 67 MB each | `du` in `worktrees/core-packs/target` | M |
| `target` is 15 GB; `seyal-core` artifacts are 11 GB of it; all third-party crates together are about 1 GB | same | M |
| Incremental caches: 2.7 GB in 674 directories (one per test crate and profile) | same | M |
| `libseyal_core` rlib is 263 MB | same | M |
| Tests and clippy run in the `--release` profile (`scripts/test.sh`, `Makefile` `check`), so every loop is an optimised build of 112k lines | scripts | M |
| `make check` runs clippy twice over the workspace (`--all-targets`, then `--lib --bins -D unreachable_pub`) | `Makefile:50` | M |
| Clippy `--all-targets` type-checks about 150 separate test crates for `seyal-core` | follows from the count | M |
| Warm clippy of `seyal-core` about 50 s; unfiltered lib tests over 10 to 15 min; 10 to 12 GB per worktree | owner | R |
| 47 worktrees exist; at 10 to 15 GB each that is several hundred GB if all are built | `git worktree list` | M count, E total |

Things that are **not** the problem [M]:

- Dependencies. `seyal-core` has 77 unique crates in its normal tree and 16 direct ones. `seyal-term` has 264, but that is the GPU and windowing stack and is not rebuilt by core edits.
- Proc macros. The workspace lock has 29 proc-macro crates, almost all from the term and platform trees. Core's own code uses `serde_derive` only (304 derive sites).
- Monomorphisation. About 42 generic functions in core; dispatch is `serde_json::Value` in and out (2,544 `json!` sites). Code is concrete, not generic-heavy.

**Conclusion.** The dominant costs are (a) the number of test binaries and (b) the size of the one compilation unit. Splitting crates addresses (b) only. Consolidating tests addresses (a) and most of the disk.

### 1.3 What causes merge conflicts [M]

Files changed relative to their merge base, counted over the 38 most recent remote branches that differ from `main`. Branches are stacked, so the counts overlap and overstate independent edits; the ranking is what matters.

| Branches | File | Why everyone edits it |
|---|---|---|
| 28 | `tests/payload_census.rs` | Per-action size table |
| 27 | `src/action_catalogue.toml` | Per-action presentation |
| 27 / 26 | `src/settings_meta.rs`, `src/settings/defs.rs` | Per-setting tables |
| 25 | `src/runtime/mod.rs` | The `Runtime` struct and constructor |
| 24 | `src/policy.rs`, `src/policy_retry.rs`, `tests/fixtures/policy-snapshot.json` | Per-action policy lists |
| 23 | `src/policy_table.rs`, `src/runtime/call.rs` | Effect list, dispatch match |
| 22 | `src/untargeted.rs`, `src/access.rs`, `ownership.txt` | Target list, gate, file map |
| 20 | `src/lib.rs` | Module list |
| 17 | `src/runtime/actions.rs` | The chained `ACTIONS` table |

Adding one action means editing up to seven source files. The literal `"host.add"` appears in 7 files and `"session.resize"` in 7 [M]. There are 457 `ActionSpec { .. }` literals and 125 `spec(..)` calls; 45 separate `handles()` functions; `call_core` has 29 string arms followed by 21 `m if x::handles(m)` guards [M].

The hub: `Runtime` has 46 fields [M]. 75 files contain `impl Runtime` (84 blocks) and 128 of 255 files name the type [M]. `ownership.txt` carries 19 `debt` lines for upward imports [M], and the architecture test states it cannot see calls through `Runtime` methods defined in another domain's file.

**Conclusion.** Conflicts come from data that is keyed by action name and spread across lists, plus one struct everything extends. Crate boundaries do not remove either. A single declaration per action and per-pack state do.

### 1.4 Why packs cannot be crates yet [M]

The pack modules are shims. `packs/review.rs` (284 lines) calls `rt.work_call` and `rt.ext_call`; `packs/plugins.rs` calls `rt.plugin_call`; `packs/automation.rs` calls `rt.job_call`, `rt.script_call`, `rt.more_call`; `packs/browser.rs` (58 lines) calls `rt.browser_call`. The implementations are inherent methods on `Runtime`. Every `PackHooks` method that does work takes `&Arc<Runtime>` or `&Runtime` (`packs/hooks.rs`).

Rust allows inherent `impl Runtime` blocks only in the crate that defines `Runtime`. So a pack crate is not a file move: every such method must first become a function over the pack's own state plus a narrow interface. That rewrite is the real cost, and it is the same work the pack design already plans as slice P5.

## 2. Do we need multiple crates?

Yes, a small number, in a fixed order, each gated on evidence. No to a crate per concern.

### 2.1 Target graph

```
seyal-protocol        (exists)  wire contract
   ^        ^
seyal-client (exists)  seyal-platform (new)  OS plumbing, private files, store primitives, lock ranks
   ^                      ^            ^
   |                seyal-terminal   seyal-agents (ADR-0005)   seyal-browser (exists, no Seyal deps)
   |                (PTY, VT,        (pure agent domain)
   |                 session)
   |                      ^            ^
   |                seyal-kernel (new)  the public pack interface: ActionDecl, Caller, CallResult,
   |                      ^             PackHooks, capability traits. Does NOT contain Runtime.
   |          +-----------+--------------------------+
   |    seyal-core (Runtime, layout, settings,   seyal-pack-review / -remote / -automation /
   |    security, events, persistence, basic      -teamwork / -plugins   (each depends on kernel,
   |    agents, server, adapters)                  never on seyal-core, never on each other unless
   |          ^                                    declared in `requires`)
   |          +-----------+--------------------------+
   |                seyal-service (new)  wires core + packs explicitly; owns seyald, seyalctl, seyal-mcp
   |                      ^
seyal-term  --[feature embedded]--> seyal-service ; service-only build links client + protocol only
```

All new crates nest under `crates/seyal-core/crates/`, as ADR-0005 already specifies for `seyal-agents`, so Core remains one unit that can move to its own repository. All are `publish = false`.

### 2.2 Crate by crate

| Crate | Responsibility and contents | Size [E] | Pays for itself? | Verdict |
|---|---|---|---|---|
| `seyal-agents` | Pure agent domain per ADR-0005: profile, identify, manifest rules, launch argv, install plans, later events, reducer, runs, orchestration data. `agents/identify.rs` has zero `crate::` imports and `agents/profile.rs` one [M] | 4k now, 10k+ planned | Yes. Millisecond tests without a runtime; the fastest-growing area stops rebuilding core. Already accepted | **Split. First.** |
| `seyal-platform` | `private`, `sync`, `lockrank`, `childenv`, `platform/`, `redact`, `limits`, `store_schema`, `store_writer`, `paging`. One of 20 files names `Runtime` (`bulk.rs`, which stays in core) [M] | 3.5k | Not for build time. It is the floor the other crates need. Store primitives live here; a separate store crate would be 2 files | **Split, as a prerequisite only** |
| `seyal-terminal` | `engine/`, `pty.rs`, `pty_input.rs`, `session.rs`, `shell_integ.rs`. `session.rs` reaches `crate::runtime` only for `err` and `screen_text` [M]. Owns the `libghostty-vt` and `portable-pty` dependencies | 6k to 8k | Yes, for two reasons: the VT/PTY core gets a compiler-enforced boundary, and the terminal-holder process (3.7) needs PTY code linkable without the runtime | **Split**, timed with the holder decision |
| `seyal-kernel` | The deliberate public interface: `ActionDecl` and schema types, `Caller`, `CallResult`, `err`, `PackHooks`, `StoreStatus`, capability traits (3.2), pack table types | 3k to 5k | Only together with pack crates. Its value is that it must stay small and stable | **Split when the first pack leaves** |
| Action registry as data | `schema.rs`, `api_schema.rs`, policy types | — | No second consumer: clients get the registry over the wire (`actions.list`). A crate would add an edge and nothing else | **Do not split.** Module of `seyal-kernel` |
| Store/persistence primitives | `store_writer`, `store_schema`, `more_store` mechanics | 1k | Too small | **Do not split.** In `seyal-platform` |
| `seyal-pack-review` | `work/`, `work_api`, `vcs/`, `gitsafe`, ship and attribution | 13k to 15k | Yes after 3.2. Largest pack; edits rebuild 15k lines instead of 112k | **Split, second pack** |
| `seyal-pack-remote` | `remote/`, hosts, forwards, compose, Connections work | 5k and growing | Yes after 3.2 | **Split, pilot candidate** |
| `seyal-pack-automation` | `jobs`, `job_spool`, `events/sched`, `events/script`, `work/tools`, `work/flow` | 6k | Yes after 3.2 | **Split** |
| `seyal-pack-teamwork` | `agents/dispatch`, `workflow`, `handover`, `orch`, tasks, runs API | 5k, will double | Yes; the orchestration stack lands here | **Split** |
| `seyal-pack-plugins` | `plugins/`, market, compat | 3k to 4k | Marginal on build time; worthwhile for isolation, since it runs outside programs | **Split last, or keep as module** (owner decision 4) |
| Browser pack | 58-line adapter over `seyal-browser` | — | No | **Do not split.** Adapter lives in `seyal-service` |
| `seyal-service` | `builtin()` pack wiring, `seyald`/`seyalctl`/`seyal-mcp`, daemon, standalone | 2k | Required: it is the only crate that may name both core and packs | **Split with the first pack** |
| `seyal-test-support` | `tests/common` (373 lines) plus fixture builders | 1k | Only if tests are spread over several crates; otherwise `mod common` is enough | **Defer** until pack crates have tests |
| `seyal-term` sub-crates | 99.7k lines, but only 9 files name `wgpu` | — | Out of scope here; no evidence gathered | **Not assessed** |

### 2.3 What the split buys, honestly

| Effect | Expectation | Label |
|---|---|---|
| Edit in one pack | Rebuilds that pack (5k to 15k lines), `seyal-service` and the tests that link it, instead of 112k lines | E |
| Edit in `seyal-kernel` or `seyal-platform` | Rebuilds everything, as today. These must be small and rarely change | E |
| Edit in `seyal-core` proper | Packs do not rebuild (they depend on kernel, not core). Core is still 60k to 65k lines | E |
| Clean build | Somewhat faster through parallel crate compilation; not the goal | E |
| Core stands alone | `cargo test -p seyal-core` compiles with no pack present. Acceptance test 6 of the pack design becomes a compiler fact, not a test profile | design |
| Merge conflicts | **No change from crates alone.** Comes from 3.1 and 3.2 | — |
| Disk | **No change from crates alone**, slightly worse (more rlibs). Comes from 3.3 | — |

### 2.4 Design questions

**Feature flags or crates for optional packs.** Crates, with no cargo feature per pack. The pack design already rejects per-pack features because they multiply the builds to qualify, and that stands. Packs stay switched at run time (`packs.<id>`). The only compile-time variation is which crate a test targets.

**Registration without core depending on a pack.** Explicit wiring in `seyal-service`: one function listing the packs, which is what `packs::hooks::builtin` is today. Not link-time collection (`inventory`-style). Reasons: six entries do not need machinery; link-time registration depends on constructor sections that can be dropped when an rlib has no referenced symbol; it adds a dependency; it makes order implicit. The existing startup check (an action with no owner, or an owner rule matching nothing, refuses to start) already catches a forgotten line.

**One service binary.** Unchanged. `seyal-service` links every pack statically. `seyald`, `seyalctl`, `seyal-mcp` and `seyal-term --service` are the same code. Pack crates are libraries, never processes or plugins.

**Orphan rule and visibility.**
- No `impl Runtime` outside `seyal-core`. Pack code takes its own state and a context (3.2).
- Types that packs and core both serialise live in the lowest crate that needs them (`seyal-kernel` or `seyal-protocol`); trait impls for them go there too.
- Everything a pack uses becomes `pub` in `seyal-kernel`. The `unreachable_pub` lint keeps the rest honest. The 46 `pub(crate)` fields stop being reachable from packs, which is the purpose.
- `PackHooks::as_any` exists for tests to downcast. Across crates, each pack's tests own their concrete type instead; core never downcasts.
- Unit tests that reach private state move with their code. Integration tests that need a full runtime depend on `seyal-service`.

**`ownership.txt` and `check-boundaries.py`.**
- A domain that becomes a crate leaves `ownership.txt`; its layer rule becomes a Cargo edge, enforced by the compiler.
- A domain may be extracted only when it has no `debt` line as importer or target. Today 19 lines exist; `agents` and `work` hold most.
- `check-boundaries.py` gains one allowlist of direct Seyal dependencies per crate (the pattern already used for `seyal-client` and `seyal-browser`), plus: no pack crate names `seyal_core`; no pack names another unless `requires` declares it.
- `check-independence.sh` builds and tests each new crate alone.
- The second mapping the pack design adds (file to owner) disappears once packs are crates.

### 2.5 Where this departs from AGENTS.md and accepted decisions

| Rule or decision | Departure | Note |
|---|---|---|
| AGENTS.md: "Modules and bins over new crates" | Adds up to 10 internal crates over time | The main departure. ADR-0005 already amended it for one crate |
| AGENTS.md: "No speculative SDK/web/mobile/plugin packages" | None intended. Pack crates are internal, unpublished, statically linked | State this in the ADR so pack crates are not read as a plugin SDK |
| AGENTS.md: Core and Term "independent future repos: own manifest" | Core becomes a crate family under `crates/seyal-core/crates/` | Core stays one movable unit; root workspace gains members |
| `docs/architecture.md` §5: "`seyal-exec` stays a module" | Reversed by `seyal-terminal` | That section asked for evidence; the holder process is the new evidence |
| `docs/design/core-packs.md` §1, §10: packs are "modules and data, not crates" | Reversed, after the module refactor completes | Per-pack cargo features and per-pack processes stay rejected |
| ADR-0005 delivery boundary: extraction needs #86 evidence and review | Kept. This plan supplies evidence; the review still happens | No departure |
| AGENTS.md: service-only build protected | Kept. `seyal-term --no-default-features` still links client and protocol only | Check extended to the new crates |

## 3. Other improvements, ranked by value over cost

| Rank | Improvement | Value | Cost | Needs crates? |
|---|---|---|---|---|
| 1 | Test binary consolidation and runner | Disk, link time, clippy time | Low | No |
| 2 | One declaration per action | Removes the conflict hot spots | Medium | No |
| 3 | Capability interfaces instead of `&Runtime` | Unblocks pack crates; real layering | High | No (prerequisite) |
| 4 | Embedded window on the client contract | One code path, enforceable boundary | Low to medium | No |
| 5 | Durable event and run log, waits as subscriptions | Recovery, agent runs, audit | Medium | No |
| 6 | Multiplexed protocol, server push, per-client view state | Latency, multi-window correctness | Medium to high | No |
| 7 | Terminal-holder process | Programs survive a service crash | High | `seyal-terminal` |

### 3.1 Test speed and disk (rank 1)

- **Consolidate.** Replace 148 `tests/*.rs` binaries with about 10 grouped binaries (`tests/<group>/main.rs` declaring the existing files as modules): security, agents, layout, persistence, protocol, packs, terminal, faults, fuzz, slow. Test names and assertions are unchanged. Expected: 157 executables to about 15; 7.4 GB [M] to under 1 GB [E]; 674 incremental directories [M] to under 60 [E].
- **Run each test in its own process.** Tests today rely on one private root (HOME, state, socket, `TMPDIR`) per binary, set by `scripts/test-runner.sh`. Merging binaries would share that root. `cargo-nextest` runs one process per test and honours the cargo target runner, so the wrapper then gives every test its own root, which is stricter than today. It is a development tool, not a linked dependency (licence check still applies). **Unverified:** that the skip-summary and `common::remove_own` logic work unchanged per test.
- **Smaller debug info.** Proposed `debug = "line-tables-only"` for the dev and test profiles (expected 30 to 50 percent smaller binaries [E]). **Dropped; not adopted.**
- **Split the loop from qualification.** Keep `--release` for `make test-full` and CI. Give the edit loop a dev-profile target. Run the second clippy pass only in `make check`, not in the loop.
- **Shared fixtures.** 145 runtime constructions in lib tests and 131 integration files that build one [M]. A lazily built template state directory copied per test would cut setup; measure before doing it.
- **Sleeps.** 363 `thread::sleep` occurrences across `src` and `tests` [M]. The durable log (3.5) turns many into subscriptions.
- Sharing third-party artifacts across worktrees is worth little: third-party output is about 1 GB of 15 [M].

### 3.2 One declaration per action (rank 2)

Today one action is described in: its `ActionSpec` (name, description, scope, a free-text `params` string parsed by `schema::args_of`), a serde struct in the handler, a dispatch arm or `handles()` list, `policy_table.rs` (effect, sensitivity), `policy_retry.rs` (idempotency, ending), `untargeted.rs` or `access::schema` (target), `packs/owners.rs` (owner), `seyal_protocol::limits` (reply class), `action_catalogue.toml` (presentation) and `profiles.rs` (MCP profile).

Design:

- One `ActionDecl` per action, in a `const` table beside its handler: name, summary, scope, typed parameter list (name, type, required, whether it names a session, pane or host), effect, sensitivity, idempotency, ending rule, reply class, and the handler function.
- Tables are plain `const` data written with `macro_rules!` at most. No proc macro, so core's build stays free of them.
- Routing is a name-to-handler map built once, replacing `call_core`'s match and the 45 `handles()` functions. The `INDEX` map in `runtime/actions.rs` already exists for specs.
- Owner is the table's contributor (core or a pack), not a prefix rule. `packs/owners.rs` shrinks to a check.
- Parameters: the declared list is the contract for validation, schema, help and MCP. The handler keeps its serde struct; one generated test per action checks the struct accepts exactly the declared names. This needs a short spike.
- Presentation stays data in TOML because users override it, but is split into one file per owner so branches stop colliding in one 959-line file.
- `policy-snapshot.json` stays as the compatibility gate, generated from the declarations.

Migration: a script generates the declarations from today's lists and a test proves old and new agree for every action. The lists are then deleted in one mechanical commit at a quiet point. The script is kept so it can be re-run after rebases. Doing it domain by domain would edit the 23-to-28-branch files repeatedly.

### 3.3 Capability interfaces instead of the hub (rank 3)

- A context value is passed to pack code in place of `&Arc<Runtime>`. It exposes small object-safe traits: sessions (read, write input, wait), layout (read, pane origin), settings (read), events (emit, subscribe), approvals (request), stores (open, save ticket, freeze), process spawn (bounded, through `childenv`), nested call (re-enters the gate as the same caller).
- Trait objects, not generics: no monomorphisation cost, and action-rate calls do not notice dynamic dispatch.
- Each pack owns one state struct, allocated lazily, as the hooks checklist already says. Its `Runtime` fields are deleted.
- Enforcement before crates exist: an architecture-test rule that files under a pack's directory may not name `Runtime`, tracked with a shrinking debt list like the existing one.
- Remove test-only fields from `Runtime` (`test_session_quota`, `test_rejected_cleanup_saturated`) along the way.
- Hooks stay shaped as request and reply, as `frozen-formats.md` requires, so a hook can later cross a process boundary.

**Do now:** introduce the context type as a thin wrapper around the runtime and change the `PackHooks` signatures to take it. Five packs implement the trait today; the change is cheap now and expensive after Teamwork and the orchestration stack land.

### 3.4 Embedded window on the client contract (rank 4)

- `Backend::Local(Arc<Runtime>)` appears in 6 term files; term imports 16 distinct `seyal_core` paths [M]. `seyal_core::embedded::Embedded` already implements `seyal_client::Calls`.
- Change `Backend` to hold the `Calls` interface for both modes. Add one explicit, reviewed fast path for screens (local `Arc<Screen>` clone) so input-to-visible latency does not regress; measure with the existing latency harness.
- Window-defined actions (`Runtime.extension_actions`) become actions a client provides to the service. That needs server-to-client requests, so it follows 3.6.
- After this, whether a window needs to carry a runtime at all becomes a packaging choice (owner decision 8).
- Not verified here: the owner's finding that window-defined actions live in the service; I confirmed only that the `extension_actions` field exists.

### 3.5 Durable event and run log (rank 5)

- Append-only segment files under the state directory. Record: sequence, boot id, time, kind, data. Each file carries a version. Size-bounded with retention; batched fsync with the bound stated.
- `events.poll` reads the in-memory tail first, then disk, so a cursor survives a restart instead of answering `restarted`.
- Waits (`session.wait`, `agent.wait`, request waits) become subscriptions: a predicate plus a cursor. This replaces bespoke condition variables (`log_cv`, `request_cv`).
- `frozen-formats.md` already reserves `timeline.jsonl` and run records. Build one log mechanism and make the runs ledger a consumer, not a second log (owner decision 6).
- Output is untrusted and may hold secrets: the log stores events, never raw terminal bytes, and passes through the existing redaction.

### 3.6 Multiplexed protocol, push, per-client view state (rank 6)

- Several in-flight requests per connection, replies correlated by id, with a fixed bound.
- Server-initiated event frames on connections that subscribed, with credit-based flow control. The current guarantee stays: a slow client cannot grow the service.
- Both negotiated in `core.hello` as features; older clients are unaffected. This is a minor, additive protocol change.
- View state (scroll position, selection, copy mode) keyed by client and session, not by session alone.
- Entry condition: the compatibility baseline (`core/packs-compat`) is merged, so the change is recorded against a frozen contract.
- Not verified here: the one-in-flight and per-session findings are the owner's; I did not trace `server.rs` in full.

### 3.7 Terminal-holder process (rank 7)

- A small process owns PTY descriptors and child process groups and keeps a bounded ring of recent output per session. It passes descriptors to the service; after a service crash the new service adopts them again and replays the ring.
- Building blocks exist: `pty::adopt`, descriptor passing, and the live-handoff path (ADR-0004).
- The holder is the same executable in another mode, so the one-binary rule holds. It must link PTY code without the runtime, which is the case for `seyal-terminal`.
- Limit to state plainly: screen state older than the ring is lost on a crash unless the holder also runs the VT engine, and then it is no longer small. Recommend the descriptor-and-ring form.
- Needs a design note: it changes recovery and authority (peer checks, who may adopt).

## 4. Sequencing

**The pack-module refactor continues first.** Reasons: packs cannot be crates while their code is `impl Runtime`; the refactor is what removes that; and cutting crates now would move the files that 20 or more branches are editing.

| Phase | Work | Entry | Exit |
|---|---|---|---|
| 0. Baseline (now) | Time clean build, warm check and clippy after touching one pack file and one kernel file, lib tests, fast suite; record `cargo build --timings`; record `target` size | Quiet machine (load under 20) | Numbers recorded with commit and machine |
| 1. Finish packs as modules (in progress) | Pack design slices P3 to P5; orchestration stack merged; hook signatures take the context type (3.3) | Now | Six packs on hooks; no pack field on `Runtime`; core suite passes with every pack off |
| 2. Tests and declarations | 3.1 then 3.2 | Open-branch count at or below about 5 for the 3.2 cut-over; 3.1 can start at once | Targets below met; the parallel lists deleted |
| 3. Leaf crates | `seyal-platform`, `seyal-agents`, `seyal-terminal` | #86 review done; no `debt` line touching the moved domain | Each builds and tests alone; action schema dump and MCP tool list identical before and after |
| 4. Kernel and packs | `seyal-kernel`, `seyal-service`, one pilot pack, measure, then the rest one PR each | `PackHooks` and the context traits unchanged for 3 weeks; pilot pack names `Runtime` nowhere | Pilot meets the check-time target or the phase stops |
| 5. Runtime behaviour | 3.4, 3.5, 3.6, then 3.7 | Compatibility baseline merged | Per item, with its own design note where authority or recovery changes |

**Where Phase 1 stands.**

| Exit condition | State |
|---|---|
| Six packs on hooks | Met |
| No pack field on `Runtime` | Met in state, not in name: `ext`, `more` and `sx` are still fields but hold only core state. `ext`: core's agents, with approval routing; what a pack keeps about one agent is an opaque slot in that agent's record. Tasks, fans and mail are Teamwork's, review comments and shipping plans Review's, each behind the pack's own lock. `more` and `sx`: core's own `more/` file and live state; configuration, buffers and copy mode (with the `[environments]` tables, which the protected-paste check reads). Each pack holds its own `more/` file, and Automation the tape recordings and captures. `tests/architecture.rs` lists every member of these fields with its type; the lists may only shrink |
| Core suite passes with every pack off | No failure outside a pack refusal: `scripts/test-core-only.sh` runs the suite with all six locked off, weekly on Linux, and `scripts/test-packs.txt` lists the 575 tests a locked pack refuses. 412 of them test that pack. The other 163 test something else and need a pack on the way, so they do not check core in this run; moving them off the pack is open. `tests/packs_core_only.rs` checks the core functions with all six off |

Phase 5 touches `server.rs`, the protocol and term; it can run beside phases 3 and 4. Phase 2's test work can run beside phase 1. Phases 3 and 4 are strictly ordered.

### Targets

| Measure | Today | Target | After phase |
|---|---|---|---|
| Test executables for `seyal-core` | 157 [M] | 15 or fewer | 2 |
| `target` after a full debug build | 15 GB [M] | 6 GB or less [E] | 2 |
| Files edited to add one action | up to 7 [M] | 1, plus optional presentation | 2 |
| Warm clippy, `seyal-core` | about 50 s [R] | 25 s or less [E] | 2 |
| Lib test wall time | over 10 to 15 min [R] | 4 min or less [E] | 2 |
| Warm check after touching one pack file | unmeasured | 10 s or less [E] | 4 |
| Files naming `Runtime` | 128 of 255 [M] | Core only; zero in packs | 4 |
| `debt` lines | 19 [M] | 0 | 4 |

### Risks and rollback

| Risk | Mitigation | Rollback |
|---|---|---|
| Test consolidation weakens isolation | Process per test; hygiene script rules extended | Revert the grouping commit; files are unchanged modules |
| Declaration cut-over collides with open work | Script-driven, done at a quiet point, re-runnable | Revert one commit; old lists return |
| `seyal-kernel` grows into a second hub | Size budget and review rule; packs may not add to it without a reason in the PR | Fold kernel back into core; packs become modules again |
| Pack crates do not improve the loop | Pilot with measurement before the rest | Stop after the pilot; one extra crate remains |
| Behaviour drift during moves | No-behaviour-change PRs; identical schema dump, MCP tool list and policy snapshot | Per-PR revert |
| More crates slow the clean build or grow disk | Measured in phase 0 and after each phase | As above |

### Safe to do immediately

Checked against the branch scan: none of these files is edited by the open branches, except where noted.

1. **Phase 0 measurements.** No code change.
2. **Runner and profile.** Add the per-test-process runner configuration (the `debug = "line-tables-only"` part was dropped). Touches root `Cargo.toml` and `scripts/test.sh` (0 branches each) and `Makefile` (8 branches, a one-line addition).
3. **Context type on `PackHooks`**, done on the integration branch itself by whoever owns `packs/hooks.rs` (15 branches touch it, so it must be the integrator's change, not a side branch).

Consolidating the test files themselves waits for a quieter point: only 4 test files are touched by 10 or more branches, but moving files makes every open test edit a rename conflict.

## 5. Decisions for the owner

| # | Decision | Recommendation |
|---|---|---|
| 1 | Amend "modules and bins over new crates"? | Yes, narrowly: a new crate is allowed when it has a compiler-enforced boundary that a test cannot give, or a second binary needs it. Record as an ADR |
| 2 | Order: packs-as-modules first, or crates now? | Modules first, with the hook-signature amendment now |
| 3 | Approve test consolidation and a process-per-test runner as the first structural change? | Yes. Largest gain, lowest risk, no architecture change |
| 4 | How many pack crates? | Pilot one (Remote), decide on numbers. Then Review, Automation, Teamwork. Plugins last or left as a module. Browser never |
| 5 | Registration style | Explicit list in `seyal-service`; no link-time collection |
| 6 | One durable log, or a separate runs ledger? | One mechanism; the runs ledger is a consumer |
| 7 | Reverse "`seyal-exec` stays a module"? | Yes, as `seyal-terminal`, when the holder process is approved; otherwise defer |
| 8 | After 3.4, should the default window still embed a runtime? | Keep `embedded` for `--local`, tests and benchmarks; decide the default from measured memory per window |
| 9 | Terminal-holder scope | Descriptors plus a bounded output ring; no VT engine in the holder. Needs its own design note |
| 10 | When is the declaration cut-over? | At the first point with about 5 or fewer open branches, after the orchestration stack lands |
| 11 | Per-pack cargo features | Still no |

## Orchestration delivery reconciliation (2026-12-26)
The amended [ADR-0005](../adr/0005-agents-crate.md) and [source-pinned dependency audit](agent-orchestration-completion.md#11-dependency-audit-and-core-independence) govern current orchestration delivery. The target graph and future package split remain options for separate evidence-gated #86/architecture decisions, not prerequisites for O0–O4 or mandatory Core dependencies on a library containing orchestration. Continue existing pack modules and ratchets; do not implement a platform/kernel/service crate stack to enable local orchestration. Core must function with Teamwork off, retain basic agent control and protective/reconciliation hooks, and eventually exclude orchestration from a standalone artifact if a physical split is approved. A switch test is functional independence, not compile-time separation. No new feature flags or package changes here.
