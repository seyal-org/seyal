#![cfg(unix)]
mod common;

use serde_json::{Value, json};
use std::{
    io::{BufReader, Read, Write},
    os::unix::fs::PermissionsExt,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[test]
fn bundled_clients_access_panes_and_capture_the_last_offscreen_frame() {
    let root = std::env::temp_dir().join(format!("seyal-mcp-test-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = root.join("runtime.sock");
    let script = root.join("hold-app.json");
    let snapshot = root.join("app.png");
    let mixed = root.join("dark-chrome-light-terminal.png");
    let capture = root.join("capture.png");
    let cli_capture = root.join("cli-capture.png");
    std::fs::write(
        &script,
        json!([
            {"action":"settings.set","params":{"key":"ui.sidebar","value":"hidden"}},
            {"action":"settings.set","params":{"key":"term.theme","value":"porcelain"}},
            {"type":"text","session":"focused","text":"printf '%s%s\\n' 'palette-' 'ready'\n"},
            {"assert_pane_text":{"pane":0,"contains":"palette-ready"}},
            {"snapshot":mixed},
            {"action":"settings.set","params":{"key":"ui.appearance","value":"light"}},
            {"action":"settings.set","params":{"key":"mcp.grant","value":true}},
            {"snapshot":snapshot},
            {"wait_ms":20000}
        ])
        .to_string(),
    )
    .unwrap();

    let binary = env!("CARGO_BIN_EXE_seyal-term");
    let mut app = Command::new(binary)
        .args([
            "--snapshot",
            snapshot.to_str().unwrap(),
            "--size",
            "960x600",
            "--script",
            script.to_str().unwrap(),
        ])
        .env("SEYAL_SOCKET", &socket)
        .env("SEYAL_STATE_DIR", root.join("state"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(120); // failure bound only: starting the app renders a GPU snapshot
    while (!socket.exists() || !snapshot.exists()) && Instant::now() < deadline {
        if let Some(status) = app.try_wait().unwrap() {
            panic!("snapshot app exited before serving its socket: {status}");
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        socket.exists() && snapshot.exists(),
        "snapshot app did not become ready"
    );
    // The shared MCP profile cannot start a program of the caller's choosing. A person still can.
    let opened = Command::new(binary)
        .args([
            "--ctl",
            "--json",
            "pane.new",
            &json!({"argv":["/bin/sh","-c","exit 0"],"title":"MCP integration pane"}).to_string(),
        ])
        .env("SEYAL_SOCKET", &socket)
        .output()
        .unwrap();
    assert!(
        opened.status.success(),
        "{}",
        String::from_utf8_lossy(&opened.stderr)
    );
    let pane: Value = serde_json::from_slice(&opened.stdout).unwrap();
    let pane_id = pane["pane"].as_str().unwrap().to_string();

    let collided = Command::new(binary)
        .args([
            "--snapshot",
            root.join("collision.png").to_str().unwrap(),
            "--size",
            "320x200",
        ])
        .env("SEYAL_SOCKET", &socket)
        .env("SEYAL_STATE_DIR", root.join("state"))
        .output()
        .unwrap();
    assert!(!collided.status.success());
    assert!(String::from_utf8_lossy(&collided.stderr).contains("snapshot client socket failed"));
    assert!(
        socket.exists(),
        "competing snapshot removed the running socket"
    );

    let mut mcp = Command::new(binary)
        .arg("--mcp")
        .env("SEYAL_SOCKET", &socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let input = mcp.stdin.as_mut().unwrap();
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","id":1,"method":"initialize"})
    )
    .unwrap();
    writeln!(input, "{}", json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"seyal_pane_new","arguments":{"argv":["/bin/sh","-c","exit 0"],"title":"MCP integration pane"}}})).unwrap();
    writeln!(input, "{}", json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"seyal_layout_get","arguments":{}}})).unwrap();
    writeln!(input, "{}", json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"seyal_ui_screenshot","arguments":{"path":capture}}})).unwrap();
    drop(mcp.stdin.take());
    let mut stdout = String::new();
    mcp.stdout
        .take()
        .unwrap()
        .read_to_string(&mut stdout)
        .unwrap();
    let status = mcp.wait().unwrap();
    assert!(status.success(), "MCP subprocess failed: {status}");
    let replies = stdout
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert!(
        replies
            .iter()
            .any(|reply| reply["id"] == 1 && reply["result"]["serverInfo"]["name"] == "seyal")
    );
    let result_text = |id| {
        replies
            .iter()
            .find(|reply| reply["id"] == id)
            .unwrap_or_else(|| panic!("missing MCP response {id}: {stdout}"))["result"]["content"]
            [0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("invalid MCP response {id}: {stdout}"))
    };
    let denied_reply = replies
        .iter()
        .find(|reply| reply["id"] == 2)
        .unwrap_or_else(|| panic!("missing MCP response 2: {stdout}"));
    assert_eq!(denied_reply["result"]["isError"], true, "{denied_reply}");
    let denied = result_text(2);
    assert!(
        denied.contains("pane.new") && denied.contains("not among"),
        "MCP pane.new should be denied: {denied}"
    );
    let layout: Value = serde_json::from_str(result_text(3)).unwrap();
    assert!(
        layout["model"]["panes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["id"] == pane_id)
    );

    let shot: Value = serde_json::from_str(result_text(4)).unwrap();
    assert_eq!(shot["source"], "offscreen");
    assert_eq!(shot["size"], json!({"width":960,"height":600}));
    assert_eq!(shot["window"]["scale"], 1.0);
    assert!(shot["window"]["display"].is_null());

    let cli = |path: &std::path::Path| {
        Command::new(binary)
            .args([
                "--ctl",
                "--json",
                "ui.screenshot",
                &json!({"path":path}).to_string(),
            ])
            .env("SEYAL_SOCKET", &socket)
            .output()
            .unwrap()
    };
    let reply = cli(&cli_capture);
    assert!(
        reply.status.success(),
        "{}",
        String::from_utf8_lossy(&reply.stderr)
    );
    let second: Value = serde_json::from_slice(&reply.stdout).unwrap();
    assert_eq!(second["size"], shot["size"]);
    let (size, pixels) = read_png(&snapshot);
    assert_eq!(size, (960, 600));
    assert_light_pixels(size, &pixels, 1.0);
    let (mixed_size, mixed_pixels) = read_png(&mixed);
    assert_eq!(mixed_size, size);
    let pixel = |pixels: &[u8], x, y| pixels.as_chunks::<3>().0[(x + y * size.0) as usize];
    // The title bar takes the dark (Graphite) or light (Porcelain) chrome.
    // Measured midway between the tab, whose shadow ends where the font puts it, and the search.
    assert_eq!(pixel(&mixed_pixels, 610, 8), [0x17, 0x18, 0x1b]);
    assert_eq!(pixel(&pixels, 610, 8), [0xf1, 0xf1, 0xf4]);
    assert_eq!(pixel(&mixed_pixels, 180, 200), [255, 255, 255]);
    assert_eq!(pixel(&pixels, 180, 200), [255, 255, 255]);
    assert_eq!(read_png(&capture), (size, pixels.clone()));
    assert_eq!(read_png(&cli_capture), (size, pixels));
    let collision = cli(&cli_capture);
    assert!(!collision.status.success());
    assert_eq!(
        std::fs::metadata(&capture).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(
        !root.join("state").exists(),
        "offscreen app persisted settings"
    );

    let _ = app.kill();
    let _ = app.wait();
    common::remove_own(root).unwrap();
}

pub fn read_png(path: &std::path::Path) -> ((u32, u32), Vec<u8>) {
    let file = std::fs::File::open(path).unwrap();
    let mut reader = png::Decoder::new(BufReader::new(file)).read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgb);
    ((info.width, info.height), buf)
}

pub fn assert_light_pixels((width, height): (u32, u32), pixels: &[u8], scale: f64) {
    let region = |left: u32, top: u32, w: u32, h: u32| {
        let physical = |v| (f64::from(v) * scale).round() as u32;
        let (x, y, w, h) = (physical(left), physical(top), physical(w), physical(h));
        assert!(x + w <= width && y + h <= height);
        (y..y + h).flat_map(move |row| {
            let start = ((row * width + x) * 3) as usize;
            pixels[start..start + w as usize * 3]
                .as_chunks::<3>()
                .0
                .iter()
        })
    };
    let dark_ink = |pixel: &&[u8; 3]| pixel.iter().all(|&byte| byte < 140);
    assert!(
        region(64, 6, 560, 24).filter(dark_ink).count() > 30,
        "chrome has no dark text"
    );
    assert!(
        region(8, 95, 400, 80).filter(dark_ink).count() > 10,
        "terminal has no dark text"
    );
    assert!(
        region(8, 95, 400, 80)
            .any(|pixel| pixel[2] > pixel[0].saturating_add(22) && pixel[0] > 105),
        "light cursor or selection is missing"
    );
    assert!(
        region(100, 200, 200, 100).all(|pixel| pixel.iter().all(|&byte| byte >= 245)),
        "pane background is not light"
    );
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires an active macOS desktop and opens a real window"]
fn live_window_presents_saved_light_theme_on_primary_display() {
    use seyal_client::Client;
    let root = std::env::temp_dir().join(format!("seyal-light-live-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(root.join("settings.json"), json!({
        "store_schema":1,
        "saved_by":"terminal integration test",
        "data":{"term.theme":"light","ui.appearance":"light","ui.sidebar":"hidden","term.cursor_blink":false,"integrations.auto_register":false}
    }).to_string()).unwrap();
    let socket = root.join("runtime.sock");
    let mut app = Command::new(env!("CARGO_BIN_EXE_seyal-term"))
        .env("SEYAL_STATE_DIR", &root)
        .env("SEYAL_SOCKET", &socket)
        .spawn()
        .unwrap();
    let result =
        std::panic::catch_unwind(|| {
            let deadline = Instant::now() + Duration::from_secs(15);
            let mut client = loop {
                if let Ok(client) = Client::connect(&socket) {
                    break client;
                }
                assert!(
                    Instant::now() < deadline,
                    "live app socket did not become ready"
                );
                thread::sleep(Duration::from_millis(40));
            };
            let session = loop {
                if let Ok(layout) = client.call("layout.get", json!({}))
                    && let Some(session) = layout["model"]["panes"]
                        .as_array()
                        .and_then(|panes| panes.first())
                        .and_then(|pane| pane["session"].as_str())
                        .filter(|session| !session.is_empty())
                    && let Ok(sessions) = client.call("session.list", json!({"match":session}))
                    && sessions
                        .as_array()
                        .is_some_and(|rows| rows.iter().any(|row| row["session"] == session))
                {
                    break session.to_owned();
                }
                assert!(
                    Instant::now() < deadline,
                    "live app model and first pane session did not become ready"
                );
                thread::sleep(Duration::from_millis(40));
            };
            client
                .call(
                    "session.type_text",
                    json!({
                        "session":session,
                        "text":"clear; printf '%s\\n' 'LIGHT THEME' 'selection sample'\n"
                    }),
                )
                .unwrap();
            let rendered = client.call("session.wait", json!({
            "session":session, "contains":"LIGHT THEME\nselection sample", "timeout_ms":5000
        })).unwrap();
            assert_eq!(rendered["matched"], true, "shell did not print light probe");
            client
                .call(
                    "session.select",
                    json!({
                        "session":session, "select":{"Start":{"x":1,"y":0,"unit":"Word"}}
                    }),
                )
                .unwrap();
            let mut attempt = 0;
            loop {
                attempt += 1;
                let path = root.join(format!("presented-{attempt}.png"));
                if let Ok(shot) = client.call("ui.screenshot", json!({"path":path})) {
                    assert_eq!(shot["source"], "presented");
                    assert_eq!(shot["window"]["display"]["primary"], true);
                    assert_eq!(shot["window"]["occluded"], false);
                    let scale = shot["window"]["scale"].as_f64().unwrap();
                    let (size, pixels) = read_png(&path);
                    assert_eq!(shot["size"], json!({"width":size.0,"height":size.1}));
                    let has_selection = pixels.as_chunks::<3>().0.contains(&[188, 214, 251]);
                    if has_selection
                        && std::panic::catch_unwind(|| assert_light_pixels(size, &pixels, scale))
                            .is_ok()
                    {
                        break;
                    }
                }
                assert!(
                    Instant::now() < deadline,
                    "no legible light frame was presented"
                );
                thread::sleep(Duration::from_millis(100));
            }
        });
    let _ = app.kill();
    let _ = app.wait();
    if let Err(failure) = result {
        eprintln!("live captures retained in {}", root.display());
        std::panic::resume_unwind(failure);
    }
    common::remove_own(root).unwrap();
}
