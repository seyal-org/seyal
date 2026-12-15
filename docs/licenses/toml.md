# toml (config file parser)

- Crates: `toml` 1.x (features `parse`, `std` only), with `toml_parser`, `toml_datetime`, `serde_spanned`, `winnow` (all pulled in by it).
- License: MIT OR Apache-2.0 (dual; Seyal uses it under Apache-2.0 terms, same as the project). Verified from the crate manifests and by `scripts/licenses.py crates/seyal-core` (no copyleft, no REVIEW lines).
- Why: the config file is TOML with line-accurate errors; the parser's spans give the line of every entry. Hand-parsing TOML was rejected (quoting, escapes, tables).
- Used only in `crates/seyal-core/src/userconfig.rs`. No network, no unsafe, no build script of its own.
