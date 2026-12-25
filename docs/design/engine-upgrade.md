# Terminal engine upgrade

Status: done on a branch 2026-12-25 with option (b2) below; macOS, golden images and GPU checks are
open. The plan was written 2026-12-23. Findings are from the core audit register (section I). Each fact is marked
**[verified]** (seen in code, the registry source or upstream on 2026-12-23) or **[assumed]**
(to be confirmed in the spike, step 1 below).

## Decision (2026-12-25): upgrade to vt-1.1.0 with a pinned git binding

- **Binding:** `libghostty-vt` from its repository at commit `2ebb50de34`, without its `vendored`
  feature. `deny.toml` allows that one repository; the dated exception ends when a crates.io
  release targets vt-1.x.
- **Engine:** vt-1.1.0 (`58deb5fb92`), built by `crates/seyal-core/scripts/engine-source.sh` from
  source checked by commit and git tree hash, with its packages checked by SHA-256, into a static
  library that cargo links through `GHOSTTY_DIR`. Zig is 0.17.1. No patches.
- **Optimize mode:** `ReleaseFast` in the product, as before; `ReleaseSafe` in `scripts/fuzz.sh`,
  asserted from the linked engine. Making the product `ReleaseSafe` stays an open decision.
- **Filters:** all kept. OSC 99 and 7501 are capped as well, OSC 5522 and image animation are kept
  from the engine, and a command cancelled by CAN or SUB no longer counts (the engine now discards
  it).
- **Answers to programs:** no new effect is registered, and `engine/vt/host.rs` drops the new kinds
  of answers (settings, capabilities, checksums, visibility).
- **Fixed by the upgrade:** the crash on a long run inside an open OSC 8 link; its test runs
  normally now. ENG-01, ENG-03 and ENG-06 are fixed upstream as well.
- **Open:** linking on macOS, the golden images, GPU checks, and the compatibility runs with real
  programs on macOS and Linux aarch64.
- **Rollback:** revert the change; the old pin, patches and Zig 0.15.2 come back with it. Nothing
  on disk depends on the engine version.

The next section and everything after it are the earlier record.

## Decision (2026-12-24): backport first, upgrade later

The move to the vt-1.x binding (section 4) is not done and stays open. It needs an unreleased git
dependency (which `deny.toml` refuses), Zig 0.17, an API rewrite and golden images checked on
Apple GPU hardware. Done instead, on the unchanged `libghostty-vt =0.2.2` and Zig 0.15.2: three upstream fixes applied
to the pinned engine source (`crates/seyal-core/engine-patches/`, prepared by
`crates/seyal-core/scripts/engine-source.sh`). They cover ENG-01, ENG-03 and a page-growth pointer
fault. The input guard keeps every filter: none of the patches touches the input table, stream or
OSC parser it depends on. Not backported: `727b8a02f` (ENG-06, conflicts; the guard's cap stays),
`83a98fa82`, and the OSC 8 fix `9313d580c` with its follow-ups `65ff54c67` and `e257bb45e`: on the
pinned commit, `9313d580c` made `fuzz_terminal` (`FUZZ_SCALE=400`, `ReleaseSafe`, case
`0x4d2b2596387350d4`) abort on input the unpatched engine handles, and the follow-ups did not stop
it. The OSC 8 long-run crash therefore stays (ignored test in `engine/vt/tests.rs`). Rollback is a
revert of that change.

The sections below are the original upgrade proposal.

## 1. What is wrong today

The engine is pinned at libghostty-vt `=0.2.2` (`crates/seyal-core/Cargo.toml:39`). Its
`-sys` build script clones `ghostty-org/ghostty` at `a887df42c5` (2026-07-11) and runs
`zig build` **[verified, libghostty-vt-sys-0.2.2/build.rs:6-7, 356-397]**. Upstream `main`
is now 2,631 commits ahead **[verified]**.

| ID | Problem | Status on `core/packs` |
|---|---|---|
| ENG-01 | VS15 after a wide char at the right margin underflows a u16 and writes out of bounds. Seyal turns on mode 2027 for every pane (`engine/vt/mod.rs`, `set_mode(GRAPHEME_CLUSTER)`) | open |
| ENG-02 | The pin sits inside a third-party `-sys` crate that advisory tools cannot see; at least seven fixes are missing | open |
| ENG-03 | One placement with `r=u32::MAX` spins the engine thread about 4.3 billion times | open |
| ENG-04 | Glyph APC on by default (about 800 MB per pane) | mitigated by a1246ce1b (glyph protocol off, APC capped at 1 MiB); **not on main** **[verified]** |
| ENG-06 | OSC 52/66/72/5522 capture grows until a terminator arrives | open (Seyal's own scanner caps OSC at 4 KiB, but the engine still buffers) |
| VTX-02 | A raw or zlib image load can hold up to 400 MB, outside the 64 MiB storage limit | open; the 1 MiB APC cap bounds one APC, not a chunked load **[assumed]** |
| SYS-04 | The engine is built ReleaseFast (no Zig safety checks) in the daemon and in fuzzing | open |
| OPS-05 | The build git-clones at build time, then Zig fetches packages: not hermetic | open |
| ENG-08 | Statically linked engine, simdutf, highway and Unicode tables are missing from the notices | open |
| ARC-07 | Untrusted output is parsed in the daemon; a crash ends every program | open; context for SYS-04 |

Upstream fixes and where they land **[verified with the GitHub compare API]**:

- `33d34cf5c` (VS15 underflow, ENG-01), `e5840bb9b` (placement geometry, ENG-03) and
  `727b8a02f` (OSC and grapheme bounds, ENG-06) all date from 2026-08-05.
- All three are ancestors of `vt-1.0.0` (`0fa3d577a5`), `vt-1.0.2` (`573c4a21e0`) and
  `vt-1.1.0` (`58deb5fb92`, 2026-12-10).
- Upstream does **not** fix VTX-02: `max_size = 400 * 1024 * 1024` is unchanged in
  `src/terminal/kitty/graphics_image.zig` at `vt-1.1.0` **[verified]**.

How the build actually picks the optimize mode **[verified]**:

- `crates/seyal-core/.cargo/config.toml` sets `LIBGHOSTTY_VT_SYS_OPTIMIZE=ReleaseFast`. Cargo
  reads that file only when it runs inside `crates/seyal-core`. `make` runs from the repo root
  (`Makefile:3` changes back to the root).
- Every `make`, `scripts/test.sh` and `scripts/fuzz.sh` path builds `--release`. The build
  script's release default is also ReleaseFast (`build.rs:333-353`), so the effective mode is
  ReleaseFast everywhere.
- A plain `cargo build` in the dev profile probably gets Zig `Debug` **[assumed]**.

## 2. Options

### (a) Same binding crate, newer source through `GHOSTTY_SOURCE_DIR`

The 0.2.2 build script accepts `GHOSTTY_SOURCE_DIR` and skips its clone **[verified,
build.rs:96-130]**. **Not viable on its own:**

- The raw bindings shipped in `libghostty-vt-sys` 0.2.2 (`src/bindings.rs`) are generated for
  `a887df42`. Upstream regenerated them for vt-1.x with +2358/-1435 lines and added
  `layouts.rs` **[verified, compare v0.2.2...675952476a]**. Linking 0.2.2's bindings against a
  vt-1.x library gives undefined behaviour.
- Every vt-1.x tag requires Zig 0.17.0 (`minimum_zig_version`, enforced by `requireZig`).
  `a887df42` needs 0.15.2 **[verified]**.
- With an override directory, nothing checks which commit was built.

Keep only the mechanism: a Seyal-owned, hash-checked source directory. That is part of the
recommendation under (b) and (c).

### (b) A binding at vt-1.0.0 or later

- crates.io has no binding newer than 0.2.2 (2026-09-28) **[verified]**.
- Binding `master` (`2ebb50de34`, 2026-12-19) pins `vt-1.1.0`. Its workspace version still
  reads 0.2.1, so it is not released **[verified]**.
- Binding licence: MIT OR Apache-2.0 **[verified]**. Rust 1.96 or later, against the pinned
  1.100.1 **[verified]**.
- Build-script changes on `master` **[verified]**:
  - `vendored` is no longer a default feature.
  - The vendored build downloads `release.files.ghostty.org/libghostty-vt/<ver>/…tar.gz` and
    checks a pinned SHA-256.
  - The vendored feature adds build dependencies `ureq` (rustls), `sha2`, `flate2` and `tar`.
  - Without `vendored`, it links a prebuilt prefix (`GHOSTTY_DIR`, or `GHOSTTY_LIB_DIR` plus
    `GHOSTTY_INCLUDE_DIR`), and `GHOSTTY_SOURCE_DIR` is ignored.
  - `LIBGHOSTTY_VT_SYS_OPTIMIZE` remains.
- Ways to take it:
  - (b1) wait for a crates.io release (preferred);
  - (b2) a git dependency pinned to a commit (Cargo.lock records it);
  - (b3) vendor the two crates as path dependencies. Avoid this: it is a new crate pair to
    maintain.

The high-level API changed a lot between v0.2.2 and `master` **[verified, file diff sizes]**:

- `render.rs` +2597/-357
- `kitty/graphics.rs` +1121/-646
- `selection.rs` and `gesture.rs` rewritten
- `screen.rs` -347, `style.rs` -401
- changes in `fmt`, `key`, `mouse` and `paste`
- `set_glyph_protocol_enabled` becomes `enable_glyph_protocol` (seen in a `master` test)

Seyal's wrapper call sites to port. Only `engine/vt/` names the crate, enforced by
`scripts/check-boundaries.py:49` **[verified]**. 2,840 lines, 905 of them tests.

- `mod.rs`
  - Setup: `Terminal::new(TerminalOptions)`, `set_mode(GRAPHEME_CLUSTER)`,
    `set_glyph_protocol_enabled`, `set_apc_max_bytes`, `set_kitty_image_storage_limit`.
  - Callbacks: `on_pty_write`, `on_xtversion`, `on_bell`, `on_clipboard_write`,
    `on_device_attributes`, `on_size`, `graphics::set_png_decoder`.
  - Iterators and encoders: `RenderState`, `RowIterator`, `CellIterator`, `key::Encoder`,
    `mouse::Encoder`, `PlacementIterator` constructors.
  - Queries: `active_screen`, `cursor_x`/`cursor_y`, `track_grid_ref`, `kitty_graphics`,
    `select_word`/`select_line`, `RgbColor::parse`, `Palette::parse_palette_entry`.
- `engine_impl.rs`: `vt_write` (in `feed`), `grid_ref`, `set_selection`, `scroll_viewport`,
  `mode(SYNC_OUTPUT | BRACKETED_PASTE)`, `set_default_cursor_blink`,
  `format_selection_alloc`/`Format`, render-state rows, cells, graphemes, style and colours,
  `scrollbar`, `is_mouse_tracking`, `paste`.
- `keys.rs`: the key encoder.
- `placeholder.rs`: placements (`image_id`, `placement_id`, `placement_render_info`, offsets,
  `z`).

Expect most of `mod.rs`, `engine_impl.rs` and `placeholder.rs` to change **[assumed]**.

- Risk: medium. Compatibility drift in rendering, selection and images; the protocol `Screen`
  type isolates clients from this.
- Effort: 2-4 days to port and test, plus validation **[estimate]**.
- Fixes: ENG-01, ENG-02 (if Seyal owns the pin), ENG-03, ENG-06. Possibly more of the seven
  reachable fixes in ENG-02.

### (c) A minimal patch set on the current pin

- Backport `33d34cf5c`, `e5840bb9b` and `727b8a02f` onto `a887df42`.
- Publish them as a patch directory plus a recorded tree hash, and build through
  `GHOSTTY_SOURCE_DIR` with the existing 0.2.2 crate and Zig 0.15.2.
- This is only safe if the patches touch no C header **[assumed; check
  `include/ghostty/vt*.h` in each diff]**.
- No API port and no toolchain change. Seyal then owns a fork with no upstream path, and the
  other ENG-02 fixes stay missing.
- Effort: about 1 day plus validation **[estimate]**.
- Fixes: ENG-01, ENG-03, ENG-06. ENG-02 only partly.

### (d) Interim input filters in Seyal (any pin, no dependency change)

These go in `VtEngine::feed`, which already scans every byte for marks (`engine_impl.rs:14-27`).

- **ENG-01:** drop U+FE0E (`EF B8 8E`) from output.
  - Visible cost: text-presentation selectors are ignored, so a few symbols draw as emoji.
  - The alternative of not turning on 2027 changes emoji clustering and does not stop a program
    from setting it itself.
  - This assumes VS15 is the only trigger, as the audit states **[assumed]**.
- **ENG-06:** after N bytes (proposed 64 KiB, above every clipboard limit) of an open OSC
  52/66/72/5522, inject `ESC \` and discard bytes until the real terminator.
- **ENG-03:** clamp `r=`/`c=` in APC `G` placement commands to the grid size, or drop the
  command.
- **VTX-02:** track the bytes of a chunked load per image id and drop the transfer above
  64 MiB (`IMAGE_STORAGE`).

Each filter is a bounded state machine with unit tests and a fuzz generator. Measure the cost
on `bench_core` flood before keeping it (the audit asks for this for ENG-03).

- Risk: low-medium. Parser drift from the engine; filters must be fail-closed.
- Effort: 1-2 days **[estimate]**.
- These are stopgaps: everything except VTX-02 is removed once (b) or (c) lands and its tests
  pass.

### Points common to every option

- **ENG-08 (licences):** the engine archive statically includes the engine (MIT **[assumed:
  read LICENSE at the tag]**), simdutf, highway, Unicode data and the Zig packages
  (`uucode` appears in the binding's build script). Their licence texts are absent from
  `THIRD_PARTY_NOTICES.txt` (from the Cargo graph only) and from the root `scripts/package.sh`
  (it copies `LICENSE` only). Licences of the bundled parts are **[assumed]** until
  inventoried at the chosen tag.
  - Add a native section to `scripts/licenses.py` and a checked-in notices file per pin.
- **SBOM:** `crates/seyal-core/scripts/supply-chain.py:135-150` finds the engine by
  regex-matching `REPO` and `COMMIT` constants in the `-sys` build.rs. Binding `master` has a
  `GHOSTTY_COMMIT` but no repo constant, so the engine entry would silently disappear;
  `tests/packaging.rs` ("the natively built terminal core is listed") would fail **[verified
  by reading both]**. Record the engine pin in a Seyal-owned file (version, commit, tarball
  SHA-256) and generate the SBOM from it.
- **Zig on this Mac:**
  - `crates/seyal-core/scripts/with-zig.sh` pins 0.15.2 with per-platform checksums and warns
    about the SDK 26.4+ link failure (ziglang#31658). This Mac also needs a local shim on
    `PATH`.
  - The upstream issue was closed 2026-03-27 with the fix on the 0.16.0 milestone. Zig 0.17.0
    (2026-10-01) and 0.17.1 (2026-11-02) exist **[verified]**.
  - Whether 0.17.x links on this Mac without the shim is **[assumed]**.
  - (b) needs Zig 0.17.x in `with-zig.sh` (new checksums); (c) keeps 0.15.2 and the shim.

## 3. Recommendation

Do (d) and the ReleaseSafe switch now, then (b) at `vt-1.1.0` with a Seyal-owned hermetic
source. Keep (c) as the fallback if the owner declines the dependency change or the port stalls.

1. **Spike (read-only, its own worktree).**
   - Build binding `master` at a fixed commit against `vt-1.1.0`. Compile the wrapper and list
     the API breaks.
   - Confirm Zig 0.17.1 links on this Mac without the shim.
   - Confirm whether the release tarball contains its Zig packages, or what
     `GHOSTTY_ZIG_SYSTEM_DIR` must hold.
   - Inventory the static components and their licences.
   - Output: a short note in the PR. No merge.
2. **Interim branch on the current pin (`core/engine-interim`).**
   - Add the (d) filters.
   - Set `LIBGHOSTTY_VT_SYS_OPTIMIZE=ReleaseSafe` for the service build, set by the build
     wrappers (`Makefile`, `scripts/test.sh`, `scripts/fuzz.sh`, both `package.sh`), not only
     `.cargo/config.toml`, which root-level commands do not read.
   - Under ReleaseSafe, ENG-01 becomes a Zig panic: a daemon abort instead of memory
     corruption. That is why the VS15 filter ships with it (ARC-07).
3. **Upgrade branch (`core/engine-vt-1.1`).**
   - Adopt the binding (b1 if released by then, else b2).
   - Seyal owns the source: a pin file holds the version, commit and tarball SHA-256. A fetch
     step in `with-zig.sh`'s style downloads once into `.tools/`, checks the hash and exports
     either `GHOSTTY_DIR` (prefix built by Seyal with `-Doptimize=ReleaseSafe`) or
     `vendored` plus `GHOSTTY_SOURCE_DIR`. The spike picks one; prefer the prefix route,
     which keeps network crates out of the Cargo graph.
   - Also add `GHOSTTY_ZIG_SYSTEM_DIR`, Zig 0.17.x and the SBOM/notices changes.
   - Port `engine/vt/`.
   - Remove the ENG-01/03/06 filters only after the matching tests pass without them. Keep the
     VTX-02 filter.
4. **Rollout and rollback.**
   - Each branch is one focused PR (or one combined PR, given the scarce macOS runner) with
     local evidence. CI asserts the engine commit and tarball hash match the pin file.
   - Rollback: revert the PR. The old pin, Zig 0.15.2 and the shim keep working, because the
     interim branch stays independent.
   - The engine's in-memory state is not persisted in an engine-specific format. Live handoff
     replays screen rows, so an upgrade across a handoff needs a check **[assumed: confirm in
     `persistence/live.rs`]**.

### Measured validation

Machine for every run: macOS arm64, release, `--locked`, quiet machine, 3 or more trials each,
per `docs/performance.md`.

- **ReleaseSafe cost.**
  - Run `scripts/test.sh --release --locked -p seyal-core --test bench_core -- --nocapture`
    under ReleaseFast and ReleaseSafe at the same commit. Record `flood_mib_s`,
    `rpc_during_flood_p99_ms`, `input_echo_p50_ms`/`p99_ms`, idle RSS and per-session RSS.
  - 10% is the investigation trigger, not a verdict. If ReleaseSafe costs more than 10% on
    flood, report it and let the owner choose; do not silently revert.
  - Also run `pty_flood` through `scripts/perf-baseline.sh` and the 200,000,000-byte workload.
- **Fuzzing under a safety-checked engine.**
  - Run `FUZZ_SCALE=400 scripts/fuzz.sh fuzz_terminal` with
    `LIBGHOSTTY_VT_SYS_OPTIMIZE=ReleaseSafe`, and once with `Debug`.
  - Add generators the fuzzer lacks today **[verified, `tests/fuzz_terminal.rs`]**:
    - VS15 after wide characters at the margin with 2027 on;
    - placements with `r`/`c` up to `u32::MAX` (today `r` is below 100,000);
    - unterminated OSC 66/72/5522 of many MiB (today only OSC 52);
    - chunked raw and zlib image loads above 64 MiB.
  - Each finding must reproduce on the old pin and not on the new one, or be caught by a
    filter.
- **Compatibility.**
  - Core: `compat_pty`, `compat_screen`, `compat_apps`, `compat_baseline`
    (`tests/fixtures/compat-baseline.json`), `terminal_fixtures`, `engine/vt/tests.rs`.
  - Term: `golden` (19 references, adapter "Apple M5 Pro"), `images`, `font_rendering`,
    `glyph_*`.
  - Never refresh a golden image to make it pass. A difference is either an explained engine
    change, reviewed by eye with before and after, or a defect.
- **Full run:** `make test-full` once at the end, plus `scripts/check-independence.sh`,
  `scripts/check-boundaries.py`, `supply-chain.py`, `licenses.py` and `tests/packaging.rs`.

## 4. Owner decisions, and what each blocks

1. **Approve the dependency change.** Move from `libghostty-vt =0.2.2` to the vt-1.x binding:
   either wait for crates.io (b1) or use a commit-pinned git dependency (b2). This blocks
   step 3.
2. **Build-time source policy:**
   - (i) a Seyal script downloads the release tarball once, checks its SHA-256, and builds
     offline after that (recommended; same pattern as Zig today);
   - (ii) the binding's `vendored` build downloads it in `build.rs` (network during build;
     adds ureq/rustls build dependencies);
   - (iii) check the tarball into the repository.

   This blocks step 3 and closing OPS-05.
3. **Release tag:** `vt-1.1.0` (recommended; latest, and what binding `master` targets) or
   `vt-1.0.2` (older binding commit). Both need Zig 0.17. This blocks step 3.
4. **ReleaseSafe in the shipped service** if the measured cost exceeds 10%. This blocks
   closing SYS-04.
5. **Interim filter behaviour:** dropping U+FE0E (a small visible change) and the 64 KiB OSC
   cap. This blocks step 2.
6. **Raise the Zig pin to 0.17.x** in `with-zig.sh` (a toolchain change, rebuilt baseline per
   `rust-toolchain.toml` policy). This blocks step 3.

Step 1 (the spike) needs no decision beyond this plan's approval.

## 5. Acceptance checklist

- [ ] A Seyal pin file records the engine version, commit and tarball SHA-256. CI fails if the
      built source differs.
- [ ] Builds work offline after the one-time fetch. No `git clone` or Zig network fetch inside
      `cargo build` (checked with the network off).
- [ ] `LIBGHOSTTY_VT_SYS_OPTIMIZE` takes the effective mode ReleaseSafe in the service, the
      tests and fuzzing, whether run from the repo root or the crate.
- [ ] Regression tests, each failing on the old pin and passing after: VS15 at the margin
      (ENG-01), a placement with `r=u32::MAX` finishing within a time bound (ENG-03), an
      unterminated OSC 52/66/72/5522 stays under a memory bound (ENG-06), a chunked image above
      64 MiB is refused (VTX-02), glyph APC off and APC capped (ENG-04 still holds after the
      port).
- [ ] `fuzz_terminal` at `FUZZ_SCALE=400` passes under ReleaseSafe and Debug with the new
      generators.
- [ ] `bench_core` flood and input-echo, ReleaseFast against ReleaseSafe, 3 trials, recorded in
      the PR. Any regression of 10% or more is explained.
- [ ] Compatibility tests and seyal-term `golden` pass. Any intended visual change has
      before/after captures at matching size.
- [ ] SBOM lists the engine with its version, commit and hash. `THIRD_PARTY_NOTICES.txt` and
      the app bundle carry the licence texts of the engine, simdutf, highway, the Unicode data
      and the Zig packages. `tests/packaging.rs` passes.
- [ ] `check-boundaries.py` (only `engine/vt` names the crate) and `check-independence.sh`
      pass. The service-only build still excludes the engine.
- [ ] `docs/security.md` SEC-F19-06 is updated to the new source policy. Audit rows ENG-01/02/
      03/06, SYS-04, OPS-05 and ENG-08 are marked with the PR.
- [ ] Rollback was tried: reverting the upgrade PR builds and passes `make test` on the old pin.
