//! Replays the provider's native Escape, Stop, transcript append, and next prompt.
use super::{common, dir, recorded_cells::RecordedCells};
use serde_json::{Value, json};
use seyal_core::{runtime::Runtime, server};
use std::{
    fs::{self, OpenOptions},
    io::{BufWriter, Write},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

const PANE: &str = r#"
export SEYAL_SOCKET="$2"
stty -echo -icanon -icrnl min 1 time 0
while [ ! -f draw ]; do sleep 0.03; done
cat menu
"$1" agent hook droid Notification < notification > notification.out 2>&1
printf '%s' "$?" > notification.status
if [ "$3" = self-allowed ]; then
    while [ ! -f return-composer ]; do sleep 0.03; done
else
    dd bs=1 count=1 of=key 2>/dev/null
fi
stty icanon icrnl
printf '\033[2J\033[H'
cat composer
while [ ! -f run-stop ]; do sleep 0.03; done
"$1" agent hook droid Stop < stop > stop.out 2>&1
printf '%s' "$?" > stop.status
if IFS= read -r prompt; then
    printf '%s' "$prompt" > next-prompt
fi
exec sleep 30
"#;

fn wait_for<T>(mut read: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        if let Some(value) = read() {
            return Some(value);
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn recorded_droid_denial_releases_managed_and_pane_escape() {
    replay_rejection(&["managed-escape", "pane-escape"]);
}

#[test]
fn an_unrecognized_droid_guard_releases_on_a_failed_stop_at_its_idle_composer() {
    replay_rejection(&["self-allowed"]);
}

fn replay_rejection(modes: &[&str]) {
    let runtime = Runtime::new();
    let socket = common::unique_socket("droid-rejection");
    let (service, endpoint) = (Arc::clone(&runtime), socket.clone());
    thread::spawn(move || server::serve(service, &endpoint).unwrap());
    common::wait_ready(&socket);
    let call = |action, params| {
        runtime
            .call(action, params)
            .unwrap_or_else(|error| panic!("{action}: {error:?}"))
    };
    let folder = dir("droid");
    let frame = |file: &str| {
        serde_json::from_slice::<RecordedCells>(&fs::read(folder.join(file)).unwrap()).unwrap()
    };
    let receipt: Value =
        serde_json::from_slice(&fs::read(folder.join("outcomes/denied-interactive.json")).unwrap())
            .unwrap();
    let menu = frame("command-approval-first-80.cells.json");
    let composer = frame("after-deny-80.cells.json");
    let tail = receipt["session_tail"].as_array().unwrap();
    let anchor = &receipt["stop"]["message_id"];
    let notice = tail.iter().position(|row| &row["id"] == anchor).unwrap();
    let (before_stop, after_stop) = tail.split_at(notice + 1);
    let transcripts = common::root().join("h/.factory/sessions");
    fs::create_dir_all(&transcripts).unwrap();
    let mut failures = Vec::new();
    for &name in modes {
        let self_allowed = name == "self-allowed";
        let work = common::unique_dir(name);
        let transcript = transcripts.join(format!(
            "{}.jsonl",
            work.file_name().unwrap().to_str().unwrap()
        ));
        let mut stop = receipt["stop"].clone();
        stop["transcript_path"] = json!(transcript);
        stop["cwd"] = json!(work);
        let mut notification: Value =
            serde_json::from_slice(&fs::read(folder.join("account-hook-permission.json")).unwrap())
                .unwrap();
        notification["session_id"] = stop["session_id"].clone();
        notification["transcript_path"] = stop["transcript_path"].clone();
        notification["cwd"] = stop["cwd"].clone();
        let mut file = BufWriter::new(fs::File::create(&transcript).unwrap());
        // The provider's session header is outside the captured tail. Recreate its identity
        // so the real hook path validates the transcript before attempting settlement.
        writeln!(
            file,
            "{}",
            json!({"type":"session_start","id":stop["session_id"]})
        )
        .unwrap();
        for row in before_stop {
            writeln!(file, "{row}").unwrap();
        }
        file.flush().unwrap();

        // The no-dialog scenario combines two real screens with the same native hook
        // receipts. A gate models the client's own choice without sending an answer.
        let before = if self_allowed {
            frame("byok-streaming-0-80.cells.json").ansi()
        } else {
            menu.ansi()
        };
        fs::write(work.join("menu"), before).unwrap();
        fs::write(work.join("composer"), composer.ansi()).unwrap();
        fs::write(work.join("notification"), notification.to_string()).unwrap();
        fs::write(work.join("stop"), stop.to_string()).unwrap();
        let launched = call(
            "agent.start",
            json!({"kind":"droid","name":name,"placement":"tab","cwd":work,
                "argv":["/bin/sh","-c",PANE,"fixture",env!("CARGO_BIN_EXE_seyalctl"),socket,name]}),
        );
        let session = &launched["session"];
        call(
            "session.resize",
            json!({"session":session,"cols":menu.cols,"rows":24}),
        );
        fs::write(work.join("draw"), []).unwrap();
        let blocked = wait_for(|| {
            let view = call("agent.get", json!({"agent":name}));
            let menu = call("agent.blocked", json!({"agent":name}));
            (view["approval_pending"] == true
                && view["report"]["state"] == "blocked"
                && view["report"]["via"] == "pane"
                && if self_allowed {
                    menu["prompt_detected"] == false && menu["can_deny"] == false
                } else {
                    menu["can_deny"] == true && menu["fingerprint"].is_string()
                })
            .then_some(menu)
        })
        .unwrap_or_else(|| {
            panic!(
                "{name}: notification did not raise the guard: {}",
                fs::read_to_string(work.join("notification.out")).unwrap_or_default()
            )
        });
        if self_allowed {
            fs::write(work.join("return-composer"), []).unwrap();
        } else if name == "managed-escape" {
            let answered = call(
                "agent.answer",
                json!({"agent":name,"choice":"deny",
                "fingerprint":blocked["fingerprint"],"digest":blocked["prompt_digest"]}),
            );
            assert_eq!(answered["keys"], json!(["Escape"]));
        } else {
            call(
                "session.send_key",
                json!({"session":session,"key":"Escape"}),
            );
        }
        wait_for(|| {
            let view = call("agent.get", json!({"agent":name}));
            view["text"]
                .as_str()
                .is_some_and(|text| {
                    text.contains("Auto (Med)") && !text.contains("Command to approve")
                })
                .then_some(())
        })
        .expect("the native composer returned");
        if self_allowed {
            assert!(!work.join("key").exists());
        } else {
            assert_eq!(fs::read(work.join("key")).unwrap(), [27], "{name}");
        }
        fs::write(work.join("run-stop"), []).unwrap();
        let status = wait_for(|| {
            fs::read_to_string(work.join("stop.status"))
                .ok()
                .filter(|s| !s.is_empty())
        });
        assert_eq!(
            status.as_deref(),
            Some("0"),
            "{name}: {}",
            fs::read_to_string(work.join("stop.out")).unwrap_or_default()
        );
        let mut file = OpenOptions::new().append(true).open(&transcript).unwrap();
        for row in after_stop {
            writeln!(file, "{row}").unwrap();
        }
        let settled = wait_for(|| {
            let view = call("agent.get", json!({"agent":name}));
            (view["state"] == "failed"
                && view["lifecycle_state"] == "idle"
                && view["approval_pending"] == false
                && view["report"]["state"] == "failed"
                && view["report"]["via"] == "pane")
                .then_some(view)
        });
        if settled.is_some() {
            // Native Escape records human activity; let the ordinary typing grace expire.
            if name == "pane-escape" {
                thread::sleep(Duration::from_secs(3));
            }
            let response = call(
                "agent.prompt",
                json!({"agent":name,"text":"next recorded prompt","timeout_ms":200}),
            );
            assert!(
                response["submission"]["generation"].is_u64(),
                "{name}: {response}"
            );
            let next = wait_for(|| {
                fs::read_to_string(work.join("next-prompt"))
                    .ok()
                    .filter(|s| !s.is_empty())
            });
            assert_eq!(next.as_deref(), Some("next recorded prompt"), "{name}");
            call("agent.close", json!({"agent":name,"confirm":true}));
        } else {
            failures.push(format!(
                "{name}: {}\nStop: {}",
                call("agent.get", json!({"agent":name})),
                fs::read_to_string(work.join("stop.out")).unwrap_or_default()
            ));
            call("session.close", json!({"session":session}));
        }
        fs::remove_file(transcript).unwrap();
        common::remove_own(work).unwrap();
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
