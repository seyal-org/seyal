# MCP adapter: what is tested

`seyal-mcp` (and `seyal-term --mcp`) speak MCP over stdio. Methods handled (`crates/seyal-core/src/mcp.rs`): `initialize`, `ping`, `tools/list`, `tools/call`, `resources/list` and `prompts/list` (both empty), `shutdown`. Tools are generated from the action registry with JSON schemas; fresh installations enable the shared `mcp` profile by default, existing installations retain their approved preference ([permissions](mcp-permissions.md)).

| Area | Test |
|---|---|
| Protocol sequence, schemas, error text, a Claude-style client sequence | `crates/seyal-core/tests/mcp_protocol.rs` |
| Bounded request and reply lines | `crates/seyal-core/tests/mcp_lines.rs` |
| Registration commands (`claude mcp add --scope user`, `codex mcp add`); settings files untouched | `crates/seyal-core/tests/mcp_registration.rs` |
| Grants, tool filtering, revocation | `crates/seyal-core/tests/grants.rs` |
| `seyal-term --mcp` over stdio | `crates/seyal-term/tests/mcp_stdio.rs` (its live-window test is ignored: needs an active macOS desktop) |

Not verified: a live authenticated Claude Code or Codex session using these tools; registration is checked as command construction only. To try by hand in a private state, set `HOME` and `SEYAL_STATE_DIR` to temporary directories and run `seyalctl setup --dry-run` to see the registration commands. Check the shared profile with `seyalctl settings.get '{"key":"mcp.grant"}'`, and turn it off or on with `seyalctl settings.set '{"key":"mcp.grant","value":false}'` or `true`.
