//! Declared CLI and MCP tools (WORK-009/010) and the capability registry (WORK-008).
mod common;

use std::{os::unix::fs::PermissionsExt, path::PathBuf, sync::Arc};

use serde_json::{Value, json};
use seyal_core::{
    access::{self, Caller},
    runtime::{ACTIONS, Runtime},
};

fn rt() -> Arc<Runtime> {
    Runtime::new()
}
fn ok(r: &Arc<Runtime>, m: &str, p: Value) -> Value {
    r.call(m, p)
        .unwrap_or_else(|e| panic!("{m}: {} {}", e.code, e.message))
}
fn code(r: &Arc<Runtime>, m: &str, p: Value) -> String {
    common::code(r.call(m, p).expect_err(m))
}
fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sytool-it-{}-{name}", std::process::id()));
    let _ = common::remove_own(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn script(d: &std::path::Path, name: &str, body: &str) -> String {
    let p = d.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.display().to_string()
}

/// Prints how many arguments it got and each one on its own line, plus a probe of the env.
const SHOW: &str = "echo \"argc=$#\"; for a in \"$@\"; do echo \"arg=[$a]\"; done; echo \"home=[$HOME]\"; echo \"pin=[$SEYAL_TOOL_PROBE]\"";

#[test]
fn cli_tools_take_validated_values_as_single_arguments_without_a_shell() {
    let d = dir("cli");
    let prog = script(&d, "show", SHOW);
    let r = rt();
    assert!(
        ACTIONS
            .iter()
            .any(|a| a.name == "tool.register" && a.scope == "approve"),
        "only a person declares tools"
    );
    let reg = |extra: Value| {
        let mut v = json!({"name":"show","kind":"cli","argv":[prog, "--label={label}", "{path}", "fixed"],
            "params":[{"name":"label","required":true,"max_len":20,"pattern":"[a-z ;$()`-]+"},
                      {"name":"path","choices":["a","b"]}], "effect":"read"});
        for (k, x) in extra.as_object().into_iter().flatten() {
            v[k] = x.clone();
        }
        r.call("tool.register", v)
    };
    reg(json!({})).unwrap();
    // Shell syntax in a value is data: one argv entry, byte for byte.
    let out = ok(
        &r,
        "tool.call",
        json!({"name":"show","args":{"label":"x; rm -rf $(id)","path":"a"}}),
    );
    let text = out["stdout"].as_str().unwrap();
    assert!(text.contains("argc=3"), "{text}");
    assert!(text.contains("arg=[--label=x; rm -rf $(id)]"), "{text}");
    assert_eq!(out["ok"], true);
    // An optional param left out drops its whole argument.
    let out = ok(&r, "tool.call", json!({"name":"show","args":{"label":"x"}}));
    assert!(out["stdout"].as_str().unwrap().contains("argc=2"));
    // Validation: option-looking, over length, bad choice, pattern, unknown, missing, non-string.
    for bad in [
        json!({"label":"x","path":"-rf"}),
        json!({"label":"this label is far too long for the declared maximum"}),
        json!({"label":"x","path":"c"}),
        json!({"label":"UPPER"}),
        json!({"label":"x","extra":"1"}),
        json!({"path":"a"}),
        json!({"label": 5}),
        json!({"label":"a\u{7}b"}),
    ] {
        assert_eq!(
            code(&r, "tool.call", json!({"name":"show","args":bad.clone()})),
            "invalid_params",
            "{bad}"
        );
    }
    // Declaration errors are refused up front.
    for (bad, why) in [
        (
            json!({"argv":[prog, "{nope}"], "params":[]}),
            "undeclared placeholder",
        ),
        (json!({"argv":["/no/such/program"]}), "missing program"),
        (json!({"name":"bad name"}), "name"),
        (json!({"params":[{"name":"p","pattern":"("}]}), "pattern"),
        (json!({"params":[{"name":"unused"}]}), "unused param"),
        (json!({"kind":"ftp"}), "kind"),
        (json!({"effect":"maybe"}), "effect"),
    ] {
        assert!(reg(bad).is_err(), "{why}");
    }
    assert_eq!(
        code(&r, "tool.call", json!({"name":"missing"})),
        "not_found"
    );
    // The child sees no inherited environment unless the tool declares the name.
    let probe = script(&d, "probe", "echo \"home=[$HOME]\"");
    ok(
        &r,
        "tool.register",
        json!({"name":"p1","kind":"cli","argv":[probe],"effect":"read"}),
    );
    ok(
        &r,
        "tool.register",
        json!({"name":"p2","kind":"cli","argv":[probe],"effect":"read","env":["HOME"]}),
    );
    assert_eq!(
        ok(&r, "tool.call", json!({"name":"p1"}))["stdout"]
            .as_str()
            .unwrap()
            .trim(),
        "home=[]"
    );
    assert!(
        ok(&r, "tool.call", json!({"name":"p2"}))["stdout"]
            .as_str()
            .unwrap()
            .trim()
            .len()
            > "home=[]".len()
    );
}

#[test]
fn cli_output_is_parsed_only_when_declared_secrets_are_scrubbed_and_time_is_bounded() {
    let d = dir("out");
    let js = script(&d, "js", "echo '{\"n\":[1,2]}'; echo oops >&2; exit 3");
    let bad = script(&d, "bad", "echo 'not json api_key=sk-AAAABBBBCCCCDDDD1234'");
    let slow = script(&d, "slow", "sleep 30");
    let r = rt();
    for (n, prog, out, effect) in [
        ("js", &js, "json", "read"),
        ("jt", &js, "text", "read"),
        ("bad", &bad, "json", "read"),
        ("slow", &slow, "text", "write"),
    ] {
        ok(
            &r,
            "tool.register",
            json!({"name":n,"kind":"cli","argv":[prog],"output":out,"effect":effect,
                // Only the slow one is meant to time out; the others tolerate a loaded machine.
                "timeout_ms": if n == "slow" { 300 } else { 20_000 }}),
        );
    }
    let v = ok(&r, "tool.call", json!({"name":"js"}));
    assert_eq!(
        (v["exit"].clone(), v["ok"].clone()),
        (json!(3), json!(false))
    );
    assert_eq!(v["parsed"], json!({"n":[1,2]}));
    assert_eq!(
        v["stderr"].as_str().unwrap().trim(),
        "oops",
        "stderr is kept apart"
    );
    let v = ok(&r, "tool.call", json!({"name":"jt"}));
    assert!(
        v["parsed"].is_null() && v["parse_error"].is_null(),
        "not declared, not parsed"
    );
    assert!(
        v["stdout"].as_str().unwrap().contains("{\"n\""),
        "raw text is untouched"
    );
    let v = ok(&r, "tool.call", json!({"name":"bad"}));
    assert!(v["parsed"].is_null() && v["parse_error"].is_string());
    assert!(
        !v["stdout"].as_str().unwrap().contains("sk-AAAABBBB"),
        "{v}"
    );
    // A timeout kills the child; the write receipt says the outcome is unknown, not failed.
    let v = ok(&r, "tool.call", json!({"name":"slow"}));
    assert_eq!(v["timed_out"], true);
    let rc = ok(&r, "receipt.get", json!({"id": v["receipt"]}));
    assert_eq!(
        (rc["outcome"].clone(), rc["actor"].clone()),
        (json!("unknown"), json!("tool.call"))
    );
}

#[test]
fn a_write_tool_needs_the_control_scope_on_every_call() {
    let d = dir("scope");
    let prog = script(&d, "w", "echo done");
    let r = rt();
    ok(
        &r,
        "tool.register",
        json!({"name":"w","kind":"cli","argv":[prog],"effect":"write"}),
    );
    ok(
        &r,
        "tool.register",
        json!({"name":"rd","kind":"cli","argv":[prog],"effect":"read"}),
    );
    let task_only = Caller {
        trust: access::Trust::Managed,
        scopes: vec!["read".into(), "task".into()],
        sessions: None,
        panes: None,
        hosts: None,
        kube_contexts: None,
        families: None,
        actions: None,
        token: None,
        approved_for: None,
        remote_grant: None,
    };
    let (w, rd) = access::with_caller(Some(task_only), || {
        (
            r.call("tool.call", json!({"name":"w"})).map_err(|e| e.code),
            r.call("tool.call", json!({"name":"rd"}))
                .map(|v| v["ok"].clone()),
        )
    });
    assert_eq!(w.unwrap_err(), "denied");
    assert_eq!(rd.unwrap(), json!(true));
    let v = ok(&r, "tool.call", json!({"name":"w"}));
    assert!(v["receipt"].is_string(), "a write leaves a receipt");
    assert_eq!(
        ok(&r, "receipt.get", json!({"id": v["receipt"]}))["outcome"],
        "succeeded"
    );
}

const FAKE_MCP: &str = r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
  case "$line" in
    *'"method":"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fake","version":"9"}}}\n' "$id";;
    *'"method":"tools/list"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","description":"echo text","inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}},{"name":"danger","description":"not allowed","inputSchema":{"type":"object"}},{"name":"fail","description":"always errors","inputSchema":{"type":"object"}}]}}\n' "$id";;
    *'"name":"fail"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"it broke"}],"isError":true}}\n' "$id";;
    *'"method":"tools/call"'*) t=$(printf '%s' "$line" | sed 's/.*"text":"\([^"]*\)".*/\1/'); printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"{\\"said\\":\\"%s\\"}"}]}}\n' "$id" "$t";;
  esac
done
"#;

#[test]
fn an_mcp_server_is_discovered_called_within_its_allow_list_and_checked_against_its_schema() {
    let d = dir("mcp");
    let srv = script(&d, "srv", FAKE_MCP);
    let r = rt();
    assert_eq!(
        code(
            &r,
            "tool.register",
            json!({"name":"m","kind":"mcp","argv":[srv]})
        ),
        "invalid_params",
        "an mcp tool needs an allow list"
    );
    ok(
        &r,
        "tool.register",
        json!({"name":"m","kind":"mcp","argv":[srv],"allow":["echo","fail","gone"],"output":"json","effect":"read","timeout_ms":20_000}),
    );
    let disc = ok(&r, "tool.discover", json!({"name":"m"}));
    assert_eq!(disc["protocol"], "2025-06-18");
    assert_eq!(disc["server"]["name"], "fake");
    let tools = disc["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 3);
    assert!(
        tools
            .iter()
            .any(|t| t["name"] == "echo" && t["allowed"] == true)
    );
    assert!(
        tools
            .iter()
            .any(|t| t["name"] == "danger" && t["allowed"] == false)
    );
    assert_eq!(
        disc["missing_allowed"],
        json!(["gone"]),
        "an allowed name the server lacks is reported"
    );
    assert!(ok(&r, "tool.list", json!({}))[0]["discovered"]["tools"].is_array());
    let v = ok(
        &r,
        "tool.call",
        json!({"name":"m","tool":"echo","args":{"text":"hello"}}),
    );
    assert_eq!(v["parsed"], json!({"said":"hello"}), "{v}");
    assert_eq!(v["ok"], true);
    // Not allowed, not offered, schema violations: refused before the call is made.
    assert_eq!(
        code(
            &r,
            "tool.call",
            json!({"name":"m","tool":"danger","args":{}})
        ),
        "denied"
    );
    assert_eq!(
        code(&r, "tool.call", json!({"name":"m","tool":"gone","args":{}})),
        "not_found"
    );
    assert_eq!(
        code(&r, "tool.call", json!({"name":"m","tool":"echo","args":{}})),
        "invalid_params"
    );
    assert_eq!(
        code(
            &r,
            "tool.call",
            json!({"name":"m","tool":"echo","args":{"text":5}})
        ),
        "invalid_params"
    );
    // A tool-level error is a typed result, not a transport failure.
    let v = ok(&r, "tool.call", json!({"name":"m","tool":"fail","args":{}}));
    assert_eq!(
        (v["ok"].clone(), v["is_error"].clone()),
        (json!(false), json!(true))
    );
    assert_eq!(v["stdout"], "it broke");
    // A server that never answers times out; one that is not an mcp server is refused.
    let hang = script(&d, "hang", "sleep 30");
    ok(
        &r,
        "tool.register",
        json!({"name":"h","kind":"mcp","argv":[hang],"allow":["x"],"effect":"read","timeout_ms":300}),
    );
    assert_eq!(code(&r, "tool.discover", json!({"name":"h"})), "timeout");
    let silent_exit = script(&d, "quit", "exit 0");
    ok(
        &r,
        "tool.register",
        json!({"name":"q","kind":"mcp","argv":[silent_exit],"allow":["x"],"effect":"read","timeout_ms":20_000}),
    );
    let c = code(&r, "tool.discover", json!({"name":"q"}));
    assert!(c == "transport_error", "{c}");
    ok(
        &r,
        "tool.register",
        json!({"name":"cli1","kind":"cli","argv":[srv]}),
    );
    assert_eq!(
        code(&r, "tool.discover", json!({"name":"cli1"})),
        "invalid_params"
    );
}

/// Answers initialize and tools/list (offering `echo`) but never replies to tools/call.
const FAKE_MCP_HANG_CALL: &str = r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
  case "$line" in
    *'"method":"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fake","version":"9"}}}\n' "$id";;
    *'"method":"tools/list"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","description":"echo","inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}}]}}\n' "$id";;
    *'"method":"tools/call"'*) sleep 30;;
  esac
done
"#;

#[test]
fn cli_parsed_json_is_scrubbed_not_only_the_raw_stdout() {
    // `parsed` is built from the raw stdout, so it must be redacted the same way.
    let d = dir("cliparsed");
    let js = script(
        &d,
        "js",
        "echo '{\"api_key\":\"sk-AAAABBBBCCCCDDDD1234\",\"ok\":1}'",
    );
    let r = rt();
    ok(
        &r,
        "tool.register",
        json!({"name":"p","kind":"cli","argv":[js],"output":"json","effect":"read","timeout_ms":20_000}),
    );
    let v = ok(&r, "tool.call", json!({"name":"p"}));
    assert_eq!(
        v["parsed"]["api_key"], "[redacted]",
        "a secret-keyed value in parsed JSON must be redacted: {v}"
    );
    assert!(
        !v.to_string().contains("sk-AAAABBBB"),
        "no secret may remain anywhere in the result: {v}"
    );
    let _ = common::remove_own(&d);
}

#[test]
fn mcp_tool_output_is_scrubbed_before_it_is_returned() {
    // SEC: MCP text and parsed JSON are untrusted and may echo a secret.
    let d = dir("mcpredact");
    let srv = script(&d, "srv", FAKE_MCP);
    let r = rt();
    ok(
        &r,
        "tool.register",
        json!({"name":"m","kind":"mcp","argv":[srv],"allow":["echo"],"output":"json","effect":"read","timeout_ms":20_000}),
    );
    let v = ok(
        &r,
        "tool.call",
        json!({"name":"m","tool":"echo","args":{"text":"sk-AAAABBBBCCCCDDDD1234"}}),
    );
    assert!(
        !v["stdout"].as_str().unwrap().contains("sk-AAAABBBB"),
        "mcp stdout must be scrubbed: {v}"
    );
    assert_eq!(
        v["parsed"]["said"], "[redacted]",
        "mcp parsed value must be scrubbed: {v}"
    );
    let _ = common::remove_own(&d);
}

#[test]
fn an_mcp_write_that_times_out_after_the_call_was_sent_is_recorded_uncertain() {
    // A write whose tools/call was sent but whose reply never came may have taken effect: it must
    // be recorded as an uncertain transport error, not a safe-to-retry failure.
    let d = dir("mcpcall");
    let srv = script(&d, "hangcall", FAKE_MCP_HANG_CALL);
    let r = rt();
    ok(
        &r,
        "tool.register",
        json!({"name":"w","kind":"mcp","argv":[srv],"allow":["echo"],"output":"json","effect":"write","timeout_ms":500}),
    );
    let e = r
        .call(
            "tool.call",
            json!({"name":"w","tool":"echo","args":{"text":"hi"}}),
        )
        .expect_err("a call with no reply must fail");
    assert_eq!(e.code, "effect_unknown", "{}: {}", e.code, e.message);
    let rl = ok(&r, "receipt.list", json!({}));
    let rc = rl
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["actor"] == "tool.call")
        .expect("the write left a receipt");
    assert_eq!(rc["outcome"], "transport_error", "{rc}");
    assert_eq!(rc["uncertain"], true, "{rc}");
    assert_eq!(rc["retry_safe"], false, "{rc}");
    let _ = common::remove_own(&d);
}

#[test]
fn the_capability_registry_describes_every_action_from_the_registry_and_observed_results() {
    let r = rt();
    let all = ok(&r, "capability.list", json!({"limit": 2000}));
    assert_eq!(all["count"].as_u64().unwrap() as usize, ACTIONS.len());
    let get = ok(&r, "capability.get", json!({"name":"session.send_text"}));
    assert_eq!(get["surfaces"]["mcp"], "session_send_text");
    assert_eq!(
        get["surfaces"]["cli"],
        "seyalctl session.send_text '<json>'"
    );
    assert_eq!(get["permissions"]["scope"], "input");
    assert_eq!(
        get["permissions"]["targets"],
        json!([{"param":"session","kind":"session"}])
    );
    assert_eq!(get["side_effects"]["class"], "write");
    assert!(
        get["params"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == "text" && p["required"] == true)
    );
    assert!(
        get["result"]["observed"].is_null(),
        "never called here: nothing is claimed"
    );
    ok(&r, "work.list", json!({}));
    assert_eq!(
        ok(&r, "capability.get", json!({"name":"work.list"}))["result"]["observed"],
        "array"
    );
    let reads = ok(&r, "capability.list", json!({"effect":"read","limit":2000}));
    assert!(
        reads["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["side_effects"]["class"] == "read" && c["permissions"]["scope"] == "read")
    );
    let q = ok(&r, "capability.list", json!({"query":"receipt"}));
    assert!(q["count"].as_u64().unwrap() >= 4);
    assert_eq!(
        code(&r, "capability.get", json!({"name":"nope.x"})),
        "not_found"
    );
    assert_eq!(
        code(&r, "capability.list", json!({"effect":"bad"})),
        "invalid_params"
    );
}

#[test]
fn an_mcp_read_that_times_out_is_a_plain_timeout() {
    // A tool declared read changes nothing, so nothing about its effect is unknown.
    let d = dir("mcpreadtimeout");
    let srv = script(&d, "hangcall", FAKE_MCP_HANG_CALL);
    let r = rt();
    ok(
        &r,
        "tool.register",
        json!({"name":"q","kind":"mcp","argv":[srv],"allow":["echo"],"effect":"read","timeout_ms":1500}),
    );
    let e = r
        .call(
            "tool.call",
            json!({"name":"q","tool":"echo","args":{"text":"hi"}}),
        )
        .expect_err("a call with no reply must fail");
    assert_eq!(e.code, "timeout", "{}", e.message);
    let _ = common::remove_own(&d);
}

#[test]
fn a_result_keeps_ordinary_data_and_hides_secrets_in_text_and_parsed() {
    let d = dir("clitypes");
    let js = script(
        &d,
        "js",
        "echo '{\"password\":\"hunter2\",\"next_page_token\":\"p2\",\"token_count\":42}'",
    );
    let r = rt();
    ok(
        &r,
        "tool.register",
        json!({"name":"p","kind":"cli","argv":[js],"output":"json","effect":"read","timeout_ms":20_000}),
    );
    let v = ok(&r, "tool.call", json!({"name":"p"}));
    assert_eq!(
        v["parsed"],
        json!({"password":"[redacted]","next_page_token":"p2","token_count":42})
    );
    assert!(!v.to_string().contains("hunter2"), "{v}");
    let _ = common::remove_own(&d);
}
