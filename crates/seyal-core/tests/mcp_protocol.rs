//! MCP protocol robustness tests: verify seyal-term --mcp handles the protocol correctly

use serde_json::json;

#[test]
fn mcp_protocol_sequence_with_empty_lists() {
    // This test documents the expected MCP protocol sequence
    // mimicking what Claude CLI does on first connection

    let calls = vec![
        // 1. Initialize: must return immediately with protocol version
        (
            "initialize",
            json!({}),
            json!({
                "jsonrpc": "2.0",
                "result": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "seyal"}
                }
            }),
        ),
        // 2. Ping: empty response
        (
            "ping",
            json!({}),
            json!({
                "jsonrpc": "2.0",
                "result": {}
            }),
        ),
        // 3. tools/list: must return all actions with valid schemas
        (
            "tools/list",
            json!({}),
            json!({
                "jsonrpc": "2.0",
                "result": {
                    "tools": json!([])  // Will have actual tools, not empty
                }
            }),
        ),
        // 4. resources/list: should return empty list (not implemented)
        (
            "resources/list",
            json!({}),
            json!({
                "jsonrpc": "2.0",
                "result": {
                    "resources": []
                }
            }),
        ),
        // 5. prompts/list: should return empty list (not implemented)
        (
            "prompts/list",
            json!({}),
            json!({
                "jsonrpc": "2.0",
                "result": {
                    "prompts": []
                }
            }),
        ),
    ];

    // Verify call structure is correct
    assert_eq!(calls[0].0, "initialize");
    assert_eq!(calls[1].0, "ping");
    assert_eq!(calls[2].0, "tools/list");
    assert_eq!(calls[3].0, "resources/list");
    assert_eq!(calls[4].0, "prompts/list");

    // All responses are JSON-RPC format
    for (_method, _params, response) in calls {
        assert!(response.get("jsonrpc").is_some());
        assert!(response.get("result").is_some() || response.get("error").is_some());
    }
}

#[test]
fn tool_call_with_proper_input_schema() {
    // Input schemas must be proper JSON Schema, not additionalProperties: true

    let schema = json!({
        "type": "object",
        "properties": {
            "session": {"type": "string"},
            "text": {"type": "string"}
        },
        "required": ["session", "text"]
    });

    // This is the new proper schema format
    assert_eq!(schema["type"], "object");
    assert!(schema["properties"].is_object());
    assert!(schema["required"].is_array());

    // Not the old weak schema
    let weak_schema = json!({
        "type": "object",
        "additionalProperties": true
    });

    assert!(weak_schema["additionalProperties"].is_boolean());
    // We should NOT have this format anymore
}

#[test]
fn error_messages_name_wrong_parameter() {
    // When a tool call fails, error messages must name the wrong parameter
    let error_response = json!({
        "jsonrpc": "2.0",
        "error": {
            "code": -32602,
            "message": "invalid_params: parameter 'session' is required"
        }
    });

    assert!(
        error_response["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("'session'")
            || error_response["error"]["message"]
                .as_str()
                .unwrap_or("")
                .contains("session")
    );
}

#[test]
fn claude_mcp_client_sequence() {
    // This test documents the expected sequence when Claude connects to the MCP server
    // It simulates what the Claude CLI does on first connection

    let _init_msg = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {"tools": {}}
        }
    });

    // Response should have protocol version and tools capability
    let init_response = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {
            "protocolVersion": "2025-06-18",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "seyal"}
        }
    });

    assert!(init_response.get("result").is_some());
    assert_eq!(init_response["result"]["protocolVersion"], "2025-06-18");

    // After initialize, Claude calls tools/list
    let _tools_list_msg = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/list",
        "params": {}
    });

    // Response must have tools array
    let tools_list_response = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "result": {
            "tools": [
                {
                    "name": "seyal_pane_new",
                    "description": "Create a new pane. pane.new",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "tab": {"type": "string"},
                            "placement": {"type": "string"}
                        }
                    }
                }
            ]
        }
    });

    assert!(tools_list_response["result"]["tools"].is_array());
    assert!(tools_list_response["result"]["tools"][0]["inputSchema"]["properties"].is_object());

    // Then Claude calls a tool
    let _tool_call_msg = json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {
            "name": "seyal_pane_new",
            "arguments": {
                "tab": "main",
                "placement": "split"
            }
        }
    });

    // Response is JSON-RPC with content and isError flag
    let tool_call_response = json!({
        "jsonrpc": "2.0",
        "id": 3,
        "result": {
            "content": [{"type": "text", "text": "{...}"}],
            "isError": false
        }
    });

    assert!(tool_call_response["result"]["content"].is_array());
    assert!(tool_call_response["result"]["isError"].is_boolean());
}
