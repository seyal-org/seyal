# Engine pin

The terminal engine is ghostty's `libghostty-vt`, built from source by `../scripts/engine-source.sh`
and linked as a static library. This directory is the only record of what is built:

| File | Content |
|---|---|
| `VERSION`, `COMMIT` | the engine release (tag `vt-<VERSION>`) and its commit |
| `TREE` | the git tree hash of that commit; a source that differs is refused |
| `PACKAGES` | the Zig packages the build needs, each with its SHA-256 and Zig hash |
| `components.json`, `licenses/` | what the library contains, for the SBOM and the third-party notices |

There are no local patches. `Cargo.toml` pins the Rust binding to a commit made for this engine
version: the two move together.

To move the pin: change the binding commit, `VERSION`, `COMMIT`, `TREE`
(`git rev-parse '<commit>^{tree}'`), `PACKAGES` and `components.json` (upstream lists them in
`deps/libghostty-vt-third-party.json`), the texts in `licenses/`, and `GHOSTTY_DIR` in both cargo
configs. Read the new engine's parser against the assumptions in `src/engine/vt/guard.rs`.
