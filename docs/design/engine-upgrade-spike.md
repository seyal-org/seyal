# Engine upgrade spike: results (step 1 of engine-upgrade.md)

Date 2026-12-23. Read-only: no Cargo.toml, Cargo.lock, `with-zig.sh` or source change in the
repo; no dependency added. All builds ran in a scratch directory outside the repo and were
removed afterwards (large outputs). Mac: arm64, macOS SDK 27.3, rustc 1.100.1.
Marks: **[run]** = I ran it and saw the result; **[read]** = from files or the GitHub API;
**[not done]** = not tested.

## 1. Does binding master compile against the wrapper?

Binding: `Uzaaft/libghostty-rs` master `2ebb50de34` (workspace version 0.2.1, pins engine
`vt-1.1.0` = `58deb5fb92`, tarball SHA-256 `e6bc7f12...eee570`) **[run]**.

Method: a scratch copy of the workspace (`git archive HEAD`), `libghostty-vt` switched to a path
dependency on the binding, linked to a prebuilt prefix via `GHOSTTY_DIR`. `cargo check -p
seyal-core --lib`.

**It does not compile.** Round 1 (name resolution) gave 6 errors with 24 unresolved names. After I
only fixed `use` paths (module moves), round 2 gave 37 type errors, all in `engine/vt/mod.rs`
and `engine_impl.rs`. `keys.rs`, `placeholder.rs`, `diacritics.rs` and `tests.rs` had no error
in this pass, but rustc stops before later phases, so 37 is a lower bound **[run]**.

Module moves (imports only): `style::{Palette,PaletteIndex,PaletteMask,RgbColor}` to
`color::{Palette,PaletteIndex,PaletteMask,Rgb}`; `screen::{GridRef,TrackedGridRef}` to
`grid_ref`; `terminal::{Mode,Point,...,SizeReportSize}` to `mode`, `point` (`Point`,
`Space`, `Coordinate`), `report`; device attributes and clipboard types to `effect`;
`graphics::{DecodePng,DecodedImage}` to `sys`.

Errors by file, with the new API each needs:

| File | Errors | Old call | New API |
|---|---|---|---|
| `mod.rs` setup (l.160-245) | 14 | `Terminal::new(TerminalOptions{cols,rows,max_scrollback})` | `Terminal::new(cols, rows)` then `set_scrollback_max_bytes` (setter generated in `terminal/keys.rs`) |
| | | `set_glyph_protocol_enabled`, `set_apc_max_bytes` | `enable_glyph_protocol(bool)`; `set_apc_max_bytes` still exists (macro) |
| | | `on_pty_write`, `on_xtversion`, `on_bell`, `on_clipboard_write`, `on_device_attributes`, `on_size` (closures) | removed. One handler type implementing `effect::OnPtyWrite`, `OnXtversion`, `OnBell`, `OnClipboardWrite`, `OnDeviceAttributes`, `OnSize`, installed through `Effects<'t,'alloc,H>`, read back with `effect_handler[_mut]` |
| | | `graphics::set_png_decoder(Some(Box))` | process-global `sys::PNG_DECODER`; trait `sys::DecodePng::decode_png(&self, alloc, data)` (note `&self`); `Bytes::new_with_alloc` gone (`Bytes::new_zeroed_in`) |
| `mod.rs` types (l.55-77, 507) | 5 | `Terminal<'a,'b>`, `GridRef<'a,'b>` | one lifetime parameter |
| `mod.rs` images (l.410, 426) | 4 | `Layer::BelowBg/BelowText/AboveText`; `placement_render_info` | bitflags `Layer::BELOW_BACKGROUND/BELOW_TEXT/ABOVE_TEXT`; `PlacementIteration::render_info(...)` |
| `mod.rs` selection (l.513-520) | 4 | `select_word(ref, SelectWordOptions)` | builder `select_word(ref).with_boundary_codepoints(..).finish()`; same for `select_line`; `GridRef` by value |
| `engine_impl.rs` copy/format (l.229-284) | 6 | `format_selection_alloc` with `FormatOptions`; `grid_ref`/`track_grid_ref` with 3 args | `fmt::Format` rewritten (`format_alloc/format_buf/format_len`); selection takes 4 args |
| `engine_impl.rs` input (l.333) | 1 | mouse `set_any_button_pressed` on a `Result` | encoder setters return `&mut Self` without `Result` |
| `engine_impl.rs` render (l.548-550) | 3 | `render::CursorVisualStyle` | gone; use `terminal::CursorStyle` / `render::Cursor` |

Not yet seen (next layers, **[assumed]**): `RowIterator`/`CellIterator`/`render` (render.rs
+2597/-357), `scrollbar`, `is_mouse_tracking`, `paste`, the key `Encoder` setup, and the
`placeholder.rs` placement fields. Upstream's `render.rs` is a large rewrite.

**Port size**: the plan's "2-4 days" holds, but at the upper end: about 3-5 days for the port
plus tests, because the callback model changes from per-closure to one effect-handler type
(touches how `replies`, `bell`, `clipboard` and `size_report` are shared today) and render and
selection are rewritten. Wrapper is 2,840 lines (905 tests); I expect roughly 40-50% of the 1,935
non-test lines to change. The protocol `Screen` isolates all callers outside `engine/vt/`.

## 2. Zig 0.17.x on this Mac, with and without the SDK shim

- Zig 0.17.1 `aarch64-macos` from ziglang.org, SHA-256 `75f1bc7a...359dd8d`; it equals the value
  in `https://ziglang.org/download/index.json` (also `0.17.0`: `b607e9b9...c536a`) **[run]**.
- `zig build` of the `vt-1.1.0` source, `-Doptimize=ReleaseSafe -Dcpu=baseline`, **without** the
  shim (system `/usr/bin/xcrun`, SDK 27.3): success in 80 s, no error **[run]**.
- Same with the shim first on `PATH` (SDK copy 26.5-tbdfix), ReleaseFast: success in 71 s
  **[run]**. The shim is not needed on this Mac with Zig 0.17.1.
- A scratch Rust program linking the static `libghostty-vt.a` (built without the shim) ran
  and parsed output (`cursor_y=Ok(1)`); the binary depends on libSystem only **[run]**.
- The plan's "[assumed] 0.17.x links without the shim" is **confirmed** for SDK 27.3. Not
  tested: SDK 26.4-26.x (the range of ziglang#31658), Linux, x86_64 **[not done]**.
- Zig 0.15.2 on SDK 27.3 without the shim was not retried **[not done]**.

## 3. Release tarball and offline builds

- The source tarball does **not** hold its Zig packages. A second published file does:
  `libghostty-vt-1.1.0-deps.tar.gz` (SHA-256 `a4165a3a...5ac8`, 24 MB unpacked), listed in the
  release `SHA256SUMS` next to the source tarball (`e6bc7f12...`); it holds exactly five
  packages in Zig-cache layout: `aro`, `highway`, `wuffs`, `translate_c`, `uucode` **[run]**.
  The binding does not use it; it downloads the source tarball and lets Zig fetch packages.
- `GHOSTTY_ZIG_SYSTEM_DIR` must therefore point at the **unpacked deps directory**
  (`libghostty-vt-1.1.0-deps/`); the binding passes it to Zig as `--system` (read from
  `build.rs`; **not run through the binding**). I ran the equivalent by hand:
  `zig build --system <deps dir> --prefix <out>` with a new empty `ZIG_GLOBAL_CACHE_DIR`,
  which `PACKAGING-LIBGHOSTTY.md` requires (otherwise Zig 0.17 can crash) **[run]**.
- It built with no network use by design (`--system` forbids fetching). I did not block the
  network at the OS level, so "offline" rests on `--system` semantics **[read]**, not on a
  network-off test **[not done]**.
- Outputs `lib/libghostty-vt.a` (static, 15.5 MB ReleaseSafe, 12.8 MB ReleaseFast),
  `.dylib`, `include/ghostty/vt.h`. Without the `vendored` feature the sys crate links such a
  prefix (`GHOSTTY_DIR`), static by default; no `ureq`/`rustls` in the graph (the Cargo
  graph added only `libghostty-vt`, `-sys`, `int-enum`, `rustversion`/`pkg-config` build deps
  **[run]**, from `cargo check` locking).
- Signatures: releases ship `.minisig` (key in `PACKAGING-LIBGHOSTTY.md`). `minisign` is not
  installed here, so I checked only SHA-256 agreement between three sources: the binding's pin,
  the downloaded file and `SHA256SUMS`. `SHA256SUMS` came from the same host, so that is not
  independent **[not done: minisign verification]**.

## 4. Statically linked components and licences (tag `vt-1.1.0`)

From `deps/libghostty-vt-third-party.json`, `build.zig.zon` and the packaged LICENSE files **[read]**:

| Component | Version | Licence | Linked into the library? |
|---|---|---|---|
| Engine (ghostty, `LICENSE`) | 1.1.0 / `58deb5fb92` | MIT | yes |
| simdutf (`pkg/simdutf/vendor`) | 9.0.0 | Apache-2.0 OR MIT (both texts present) | yes (206 symbols) |
| highway | 1.2.0 | Apache-2.0 OR BSD-3-Clause (both texts present) | yes (73 symbols) |
| wuffs | 0.4.0-alpha.10 | Apache-2.0 OR MIT (both texts present) | yes (538 symbols); image decoding |
| uucode (+ generated Unicode tables) | 0.2.0 | MIT AND Unicode-3.0 | yes (tables compiled in; no symbols) |
| translate_c | 2.0.0 | MIT | marked "linked", really a build helper |
| aro (via translate_c) | 0.0.0 | MIT AND Unicode-3.0 | build only |

- No GPL, LGPL, MPL, proprietary or unlicensed component. All are MIT, Apache-2.0, BSD-3 or
  Unicode-3.0 (permissive; needs the notice kept). **Nothing to flag as non-permissive.**
- Gaps to fix for ENG-08: (a) uucode's `LICENSE.md` points to `./licenses/LICENSE_unicode`
  and `LICENSE_Bjoern_Hoehrmann`, but the packaged copy has **no `licenses/` directory**. The
  Unicode-3.0 text exists in `aro`'s `LICENSE-UNICODE`; the Hoehrmann (MIT-style UTF-8 DFA)
  text must be taken from upstream uucode. (b) The `highway` dual-licence choice and the
  `simdutf`/`wuffs` choice should be recorded (we take MIT / BSD-3 respectively, or both).
  (c) The engine's own `LICENSE` is MIT with "Ghostty contributors"; fonts and themes in
  the full app (`.zon` lists them) are not in the lib-vt archive.
- Counts of symbol names were taken with `nm` on the static archive **[run]**.

## 5. Plan items touching these findings

- **"Do the three upstream fixes touch a C header?"** No **[read, GitHub API]**:
  `33d34cf5c` only `src/terminal/Terminal.zig`; `e5840bb9b` three kitty files including
  `src/terminal/c/kitty_graphics.zig` (an internal change: i64 arithmetic in the viewport
  check, plus a test; same signatures); `727b8a02f` seven Zig files incl. `page.zig`,
  `PageList.zig`, `osc.zig`, and a **new** `snapshot/grid.zig`. No `include/ghostty/*.h`.
  **But the backport in (c) is not mechanical**: applied to `a887df42c5` with `git apply
  --reject`, `33d34cf5c` loses 1 hunk, `e5840bb9b` 1 hunk, `727b8a02f` 4 hunks (3 in
  `PageList.zig`, 1 in `Terminal.zig`), and its `snapshot/grid.zig` does not exist at the old
  pin **[run]**. Option (c) is therefore more than "about 1 day": 2-3 days, with manual
  conflict resolution inside the page list, and weaker verification.
- **"Live handoff persists engine state?"** Refuted for engine-specific state: handoff
  sends the protocol `Screen` as VT text (`persistence/live.rs` `replay(&Screen)`, schema
  `seyal.handoff.live/1`) and the successor feeds it to a fresh engine **[read]**. Only
  `engine/vt/` names the crate. A handoff across versions needs one test (old daemon to new),
  not a format migration **[not run]**.
- **"ReleaseSafe default in the binding"**: the build script's `LIBGHOSTTY_VT_SYS_OPTIMIZE`
  override still exists; with a prefix route Seyal picks the mode itself (`-Doptimize=`).

## Recommendation, risks, effort

**Next step:** take the owner decisions 1-3 and 6 (dependency, source policy, tag, Zig
0.17). Recommend: (b2) git dependency pinned to `2ebb50de34` **without** `vendored`, and the
**prefix route**: a pin file holds Zig 0.17.1 and the engine `vt-1.1.0` source and deps
tarballs with their SHA-256 values; a `with-zig.sh`-style script downloads them once into
`.tools/`, builds the prefix (`zig build --system <deps> -Doptimize=ReleaseSafe -Dcpu=baseline`
with an empty global cache) and exports `GHOSTTY_DIR`. This removes the `git clone`, the Zig
network fetch, `ureq`/`rustls` from the Cargo graph, and the macOS shim. Then start the port
branch.

**Risks:**
1. The binding is a git dependency at an unreleased 0.2.1 with a large API change; each
   rebase on its master repeats part of the port. Pin one commit; ask for a crates.io release.
2. The effect-handler model and the render rewrite are where behaviour (bells, clipboard,
   replies, selection, image layers) may drift; compat and golden tests must be the gate.
3. Zig and engine pins: the release `.minisig` was not verified here; the pin file's SHA-256
   is then the only trust anchor. Verify with minisign when pinning.
4. SDK 26.4-26.x and Linux not tested with 0.17.x.
5. Prefix route builds outside Cargo: `cargo build` needs the prefix to exist (clear error
   needed), and cross-compile needs a prefix per target.

**Effort (revised from evidence):** port and tests 3-5 days (was 2-4); tooling (pin file,
fetch script, SBOM from pin file, notices incl. missing uucode licence texts) 1-2 days;
validation (bench, fuzz, golden, compat) 1-2 days. Total about 6-9 days. Option (c)
revised to 2-3 days and keeps Zig 0.15.2 plus the shim.
