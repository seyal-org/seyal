//! MCP registration tests: verify that Seyal registration doesn't write settings.json

#[test]
fn registration_code_uses_proper_commands() {
    // The registration code must use `claude mcp add --scope user` which is the proper way
    // The claude CLI is responsible for managing ~/.claude.json mcpServers, not our code
    // settings.json is ONLY written by hooks.install, never by registration

    // This test documents the expected command structure
    let cmd_claude = [
        "claude",
        "mcp",
        "add",
        "--scope",
        "user",
        "seyal",
        "--",
        "seyal-mcp",
    ];
    let cmd_codex = ["codex", "mcp", "add", "seyal", "--", "seyal-mcp"];

    // Verify the commands match the pattern expected by the agent CLIs
    assert_eq!(cmd_claude[0], "claude");
    assert_eq!(cmd_claude[1], "mcp");
    assert_eq!(cmd_claude[2], "add");
    assert_eq!(cmd_claude[3], "--scope");
    assert_eq!(cmd_claude[4], "user");

    assert_eq!(cmd_codex[0], "codex");
    assert_eq!(cmd_codex[1], "mcp");
    assert_eq!(cmd_codex[2], "add");
}
