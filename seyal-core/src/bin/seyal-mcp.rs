//! seyal-mcp: MCP server on stdio, bridging to the running Seyal (starts it if needed).
#![deny(clippy::unwrap_used, clippy::expect_used)]

fn main() -> anyhow::Result<()> {
    seyal_core::redact::install_panic_hook();
    seyal_core::integrations::mcp_stdio(None)
}
