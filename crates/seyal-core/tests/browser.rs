mod common;

// Agent browser (BROWSER-001..008) against a real Chromium-family browser. Self-skips, saying
// why, when none is installed. Pages are `data:` URLs: nothing leaves the machine.

use serde_json::{Value, json};
use seyal_core::{
    access::{Caller, Trust},
    runtime::Runtime,
};
use std::sync::Arc;

const PAGE: &str = r#"<!doctype html><title>Start</title>
<h1>Agent page</h1>
<button id=go onclick="console.error('boom'); window.seyal.send({hello: 1}); document.title='clicked'">Go</button>
<input aria-label=Email id=email>
<button onclick="window.__c = confirm('Delete everything?')">Ask</button>
<div style="position:relative;height:40px">
  <button style="position:absolute;inset:0">Hidden</button>
  <div style="position:absolute;inset:0;background:white" id=cover></div>
</div>"#;

fn data_url(html: &str) -> String {
    let mut s = String::from("data:text/html,");
    for b in html.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

fn browser_available() -> bool {
    match seyal_browser::discover::find("") {
        Ok(_) => true,
        Err(tried) => {
            common::skipped(&format!(
                "no Chromium-family browser installed (tried {} places); set SEYAL_BROWSER",
                tried.len()
            ));
            false
        }
    }
}

fn ok(rt: &Arc<Runtime>, m: &str, p: Value) -> Value {
    rt.call(m, p.clone())
        .unwrap_or_else(|e| panic!("{m} {p}: {} {}", e.code, e.message))
}

fn ref_of(snapshot: &str, needle: &str) -> String {
    let line = snapshot
        .lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("{needle} not in snapshot:\n{snapshot}"));
    let start = line.find("[ref=").expect("ref") + 5;
    line[start..]
        .trim_end_matches(']')
        .split(']')
        .next()
        .unwrap()
        .to_string()
}

#[test]
fn agent_drives_the_page_and_the_page_talks_back() {
    if !browser_available() {
        return;
    }
    let rt = Runtime::new();
    let opened = ok(&rt, "browser.open", json!({"url": data_url(PAGE)}));
    let b = opened["browser"].as_str().unwrap().to_string();
    assert_eq!(opened["page"]["title"], "Start");

    let snap = ok(&rt, "browser.snapshot", json!({"browser": b}));
    let text = snap["snapshot"].as_str().unwrap();
    assert!(text.contains("heading \"Agent page\" [level=1]"), "{text}");
    assert_eq!(snap["untrusted"], true);
    let go = ref_of(text, "button \"Go\"");
    let email = ref_of(text, "textbox \"Email\"");

    // Click: the answer carries the consequence (title, console error, page message).
    let c = ok(&rt, "browser.click", json!({"browser": b, "ref": go}));
    assert_eq!(c["title"], "clicked", "{c}");
    assert_eq!(c["new"]["console_errors"], 1, "{c}");
    assert_eq!(c["new"]["messages"], 1, "{c}");

    // Fill replaces the content and reads back the value.
    ok(
        &rt,
        "browser.fill",
        json!({"browser": b, "ref": email, "text": "old"}),
    );
    let f = ok(
        &rt,
        "browser.fill",
        json!({"browser": b, "ref": email, "text": "a@b.c"}),
    );
    assert_eq!(f["value"], "a@b.c");

    // A covered element is refused with the reason, never clicked through.
    let hidden = ref_of(text, "button \"Hidden\"");
    let e = rt
        .call("browser.click", json!({"browser": b, "ref": hidden}))
        .unwrap_err();
    assert_eq!(e.code, "not_clickable");
    assert!(e.message.contains("covered by div#cover"), "{}", e.message);

    // Dialogs never hang the page: confirm is dismissed and reported.
    let ask = ref_of(text, "button \"Ask\"");
    let d = ok(&rt, "browser.click", json!({"browser": b, "ref": ask}));
    assert_eq!(d["new"]["dialogs"], 1, "{d}");
    assert_eq!(
        ok(
            &rt,
            "browser.eval",
            json!({"browser": b, "expression": "window.__c"})
        )["value"],
        false
    );

    // Everything the page said is in the event feed, in order.
    let ev = ok(&rt, "browser.events", json!({"browser": b}));
    let kinds: Vec<&str> = ev["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    for k in ["navigated", "console_error", "message", "dialog"] {
        assert!(kinds.contains(&k), "{k} missing from {kinds:?}");
    }
    let msg = ev["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "message")
        .unwrap();
    assert_eq!(msg["data"], json!({"hello": 1}));
    let dialog = ev["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "dialog")
        .unwrap();
    assert_eq!(
        (dialog["message"].as_str(), dialog["handled"].as_str()),
        (Some("Delete everything?"), Some("dismissed"))
    );
    // Waiting for new events returns at once when one arrives, empty after the timeout.
    let after = ev["seq"].as_u64().unwrap();
    let none = ok(
        &rt,
        "browser.events",
        json!({"browser": b, "after": after, "wait_ms": 50}),
    );
    assert_eq!(none["events"], json!([]));

    // Keys, waits.
    ok(&rt, "browser.press", json!({"browser": b, "key": "Tab"}));
    ok(
        &rt,
        "browser.wait",
        json!({"browser": b, "text": "Agent page", "timeout_ms": 2000}),
    );
    assert_eq!(
        rt.call(
            "browser.wait",
            json!({"browser": b, "text": "absent", "timeout_ms": 200})
        )
        .unwrap_err()
        .code,
        "timeout"
    );

    // Screenshot lands in a private file.
    let shot = ok(&rt, "browser.screenshot", json!({"browser": b}));
    let bytes = std::fs::read(shot["path"].as_str().unwrap()).unwrap();
    assert_eq!(&bytes[..4], b"\x89PNG");

    // After navigation old refs are stale (never silently another element); disallowed schemes refused.
    ok(
        &rt,
        "browser.navigate",
        json!({"browser": b, "url": data_url("<button>Other</button>")}),
    );
    assert_eq!(
        rt.call("browser.click", json!({"browser": b, "ref": go}))
            .unwrap_err()
            .code,
        "stale_ref"
    );
    assert_eq!(
        rt.call(
            "browser.navigate",
            json!({"browser": b, "url": "file:///etc/passwd"})
        )
        .unwrap_err()
        .code,
        "denied"
    );

    ok(&rt, "browser.close", json!({"browser": b}));
    assert_eq!(ok(&rt, "browser.list", json!({}))["browsers"], json!([]));
}

#[test]
fn a_person_picks_an_element_for_the_agent() {
    if !browser_available() {
        return;
    }
    let rt = Runtime::new();
    let b = ok(
        &rt,
        "browser.open",
        json!({"url": data_url("<p>Text</p><button>Wrong colour</button>")}),
    )["browser"]
        .as_str()
        .unwrap()
        .to_string();
    let target = ref_of(
        ok(&rt, "browser.snapshot", json!({"browser": b}))["snapshot"]
            .as_str()
            .unwrap(),
        "button",
    );
    // The page cannot forge a pick: the pick binding exists only in the picker's isolated world.
    let forged = ok(
        &rt,
        "browser.eval",
        json!({"browser": b, "expression": "typeof __seyalPick"}),
    );
    assert_eq!(forged["value"], "undefined");

    let picker = {
        let (rt, b) = (rt.clone(), b.clone());
        std::thread::spawn(move || {
            rt.call(
                "browser.pick",
                json!({"browser": b, "prompt": "Which one?", "timeout_ms": 20000}),
            )
        })
    };
    // Stand in for the person: once the outline is showing, click the button.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let shown = ok(
            &rt,
            "browser.eval",
            json!({"browser": b,
            "expression": "[...document.querySelectorAll('div')].some(d => d.textContent === 'Which one?')"}),
        );
        if shown["value"] == true {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "picker never appeared"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // The picker swallows the click, so the page itself sees nothing.
    let _ = rt.call("browser.click", json!({"browser": b, "ref": target}));
    let picked = picker.join().unwrap().unwrap();
    assert_eq!(picked["ref"], target.as_str(), "{picked}");
    assert_eq!(picked["text"], "Wrong colour");
    assert_eq!(picked["tag"], "button");
}

fn pane_caller(pane: &str, scopes: &[&str]) -> Caller {
    Caller {
        trust: Trust::Managed,
        scopes: scopes.iter().map(|s| s.to_string()).collect(),
        sessions: Some(vec![format!("s-{pane}")]),
        panes: Some(vec![pane.into()]),
        hosts: None,
        kube_contexts: None,
        families: None,
        actions: None,
        token: None,
        approved_for: None,
        remote_grant: None,
    }
}

#[test]
fn pane_agents_use_only_their_own_browsers() {
    if !browser_available() {
        return;
    }
    let rt = Runtime::new();
    let mine = pane_caller("p1", &["read", "input"]);
    let other = pane_caller("p2", &["read", "input"]);
    rt.gate(&mine, "browser.open", &json!({}))
        .expect("a pane agent may open a browser");
    let reader = pane_caller("p3", &["read"]);
    assert_eq!(
        rt.gate(&reader, "browser.open", &json!({}))
            .unwrap_err()
            .code,
        "denied"
    );

    let opened =
        seyal_core::access::with_caller(Some(mine.clone()), || rt.call("browser.open", json!({})))
            .unwrap();
    let b = opened["browser"].as_str().unwrap().to_string();
    assert_eq!(opened["owner_pane"], "p1");

    let theirs = seyal_core::access::with_caller(Some(other.clone()), || {
        (
            rt.call("browser.list", json!({})).unwrap(),
            rt.call("browser.snapshot", json!({"browser": b})),
        )
    });
    assert_eq!(
        theirs.0["browsers"],
        json!([]),
        "another pane does not even see it"
    );
    assert_eq!(theirs.1.unwrap_err().code, "not_found");
    let own = seyal_core::access::with_caller(Some(mine.clone()), || {
        rt.call("browser.list", json!({})).unwrap()
    });
    assert_eq!(own["browsers"].as_array().unwrap().len(), 1);

    // Closing is task scope, but a pane agent may close its own browser (and only its own).
    let close = json!({"browser": b});
    rt.gate(&other, "browser.close", &close)
        .expect("gate defers ownership to the handler");
    let denied =
        seyal_core::access::with_caller(Some(other), || rt.call("browser.close", close.clone()));
    assert_eq!(denied.unwrap_err().code, "not_found");
    rt.gate(&mine, "browser.close", &close)
        .expect("its own browser");
    seyal_core::access::with_caller(Some(mine), || rt.call("browser.close", close.clone()))
        .unwrap();
    assert_eq!(ok(&rt, "browser.list", json!({}))["browsers"], json!([]));
}

#[test]
fn a_page_cannot_forge_the_click_that_picks_an_element() {
    // BRW-03: a click the page dispatches itself has isTrusted false and is not the person's pick;
    // a real one still is, and the pick is labelled untrusted (BRW-05).
    if !browser_available() {
        return;
    }
    let rt = Runtime::new();
    let b = ok(
        &rt,
        "browser.open",
        json!({"url": data_url("<button id=x>Real</button>")}),
    )["browser"]
        .as_str()
        .unwrap()
        .to_string();
    let target = ref_of(
        ok(&rt, "browser.snapshot", json!({"browser": b}))["snapshot"]
            .as_str()
            .unwrap(),
        "button",
    );
    let picker = {
        let (rt, b) = (rt.clone(), b.clone());
        std::thread::spawn(move || {
            rt.call("browser.pick", json!({"browser": b, "timeout_ms": 20000}))
        })
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while ok(
        &rt,
        "browser.eval",
        json!({"browser": b, "expression": "!!window.__seyalPickCleanup || [...document.querySelectorAll('div')].length > 0"}),
    )["value"]
        != true
    {
        assert!(
            std::time::Instant::now() < deadline,
            "picker never appeared"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    ok(
        &rt,
        "browser.eval",
        json!({"browser": b, "expression": "document.getElementById('x').dispatchEvent(new MouseEvent('click', {bubbles: true, cancelable: true})); 1"}),
    );
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!picker.is_finished(), "a forged click ended the pick");
    let _ = rt.call("browser.click", json!({"browser": b, "ref": target}));
    let picked = picker.join().unwrap().unwrap();
    assert_eq!(picked["tag"], "button", "{picked}");
    assert_eq!(picked["untrusted"], true);
}
