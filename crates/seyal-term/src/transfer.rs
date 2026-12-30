//! Upload and download files from a saved-host pane (CONN-013, #458). A drop on a pane that runs on
//! a saved host asks first (the upload card), then each file goes through `host.copy_to`; a
//! download asks for the remote path and a folder and goes through `host.copy_from`. Both run off
//! the UI thread, report progress from Core's `host.transfer` events, and stop with
//! `host.copy_cancel`. A cancelled copy leaves its `.seyal-part` file, so repeating resumes it.
//! Panes that are local, or whose place Core does not know, keep inserting the dropped path.

use super::*;
use std::path::{Path, PathBuf};

/// Files waiting for the person's answer on the upload card.
pub(super) struct PendingUpload {
    session: String,
    host_id: String,
    label: String,
    dir: String,
    files: Vec<PathBuf>,
}

/// The transfer in flight: what the palette's cancel row and the finished message use.
pub(super) struct Live {
    host_id: String,
    id: String,
    verb: &'static str,
    name: String,
    index: usize,
    of: usize,
    bytes: u64,
    total: u64,
}

/// One copy of a batch.
struct Job {
    method: &'static str,
    params: Value,
    name: String,
}

/// How a batch ended, for the message the person reads.
pub(super) struct Report {
    verb: &'static str,
    host: String,
    done: Vec<String>,
    failed: Option<(String, String, String)>,
    cancelled: Option<String>,
}

pub(super) enum Step {
    Started {
        id: String,
        host_id: String,
        verb: &'static str,
        name: String,
        index: usize,
        of: usize,
    },
    Finished(Report),
}

/// The folder downloads go to unless another is chosen: the system's download folder when it
/// exists, else the home folder.
pub(super) fn downloads_dir() -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    std::env::var("XDG_DOWNLOAD_DIR")
        .ok()
        .filter(|d| Path::new(d).is_dir())
        .or_else(|| {
            let d = format!("{home}/Downloads");
            Path::new(&d).is_dir().then_some(d)
        })
        .unwrap_or(home)
}

fn percent(bytes: u64, total: u64) -> u64 {
    (bytes.min(total) * 100).checked_div(total).unwrap_or(0)
}

impl App {
    /// A dropped file on a pane that runs on a saved host. True when this took it (the card is
    /// up or the person was told why not); false leaves today's behaviour to the caller.
    pub(super) fn drop_upload(&mut self, session: &str, path: &Path) -> bool {
        let Some(pane) = self
            .views
            .iter()
            .find(|v| v.session == session)
            .map(|v| v.pane.clone())
        else {
            return false;
        };
        if let Some(pending) = &mut self.pending_upload {
            if pending.session != session {
                // One card at a time: a drop elsewhere waits until this one is answered.
                self.failed(
                    "Couldn't upload",
                    "Answer the upload card before dropping files on another pane",
                );
                return true;
            }
            if path.is_file() && !pending.files.iter().any(|f| f == path) {
                pending.files.push(path.to_path_buf());
                self.show_upload_card();
            }
            return true;
        }
        let Some(row) = self.panels.pane_metadata(&pane) else {
            return false;
        };
        let (Some(saved), Some(_), false) = (&row.saved_host, &row.host, row.endpoint_unknown)
        else {
            return false;
        };
        let (host_id, label) = (saved.id.clone(), saved.label.clone());
        if !path.is_file() {
            self.failed("Couldn't upload", "Only files can be uploaded, not folders");
            return true;
        }
        let Some(hosts) = self.read_answer("host.list", json!({})) else {
            // Without it the upload could go to another folder than the host's.
            self.failed(
                "Couldn't upload",
                "The service is busy. Drop the file again in a moment",
            );
            return true;
        };
        let dir = hosts
            .as_array()
            .into_iter()
            .flatten()
            .find(|h| h["host_id"] == host_id.as_str())
            .and_then(|h| h["upload_dir"].as_str().map(str::to_owned))
            .unwrap_or_else(|| "~".to_owned());
        self.pending_upload = Some(PendingUpload {
            session: session.to_owned(),
            host_id,
            label,
            dir,
            files: vec![path.to_path_buf()],
        });
        self.show_upload_card();
        true
    }

    fn show_upload_card(&mut self) {
        let Some(p) = &self.pending_upload else {
            return;
        };
        let names: Vec<String> = p
            .files
            .iter()
            .map(|f| {
                f.file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
            })
            .collect();
        let mut summary = super::paste_card::summarize("", &[], &p.label);
        summary.upload = Some(super::paste_card::Upload {
            host: super::panels::plain(&p.label, 64),
            dir: p.dir.clone(),
            files: names,
        });
        self.announce(super::paste_card::title(&summary));
        self.paste_summary = Some(summary);
        self.paste_focus = super::request_layout::Target::NotNow;
        self.set_overlay(Overlay::Paste);
        self.force_dirty = true;
    }

    /// The person said yes on the upload card.
    pub(super) fn start_upload(&mut self, p: PendingUpload) {
        let jobs = p
            .files
            .iter()
            .filter_map(|f| {
                let name = f.file_name()?.to_str()?.to_owned();
                let remote = format!("{}/{name}", p.dir.trim_end_matches('/'));
                Some(Job {
                    method: "host.copy_to",
                    params: json!({"host_id": p.host_id, "local_path": f, "remote_path": remote}),
                    name,
                })
            })
            .collect::<Vec<_>>();
        if jobs.len() != p.files.len() {
            self.failed(
                "Couldn't upload",
                "A file name is not valid text, so it was not uploaded",
            );
            return;
        }
        self.run_transfers("Uploading", p.label, jobs);
    }

    /// Runs a copy the window did not build itself (the Download form): it still says that the
    /// person asked, and it can be cancelled.
    pub(super) fn run_one_transfer(&mut self, name: &str, params: Value) {
        let Some(host_id) = params["host_id"].as_str() else {
            return self.fail(name, "invalid_params", "host_id is missing");
        };
        let label = self
            .conn
            .hosts
            .iter()
            .find(|h| h.id == host_id)
            .map_or_else(|| host_id.to_owned(), |h| h.label.clone());
        let file = params["remote_path"]
            .as_str()
            .and_then(|p| p.rsplit('/').next())
            .unwrap_or("file")
            .to_owned();
        let verb = if name == "host.copy_to" {
            "Uploading"
        } else {
            "Downloading"
        };
        let method = if name == "host.copy_to" {
            "host.copy_to"
        } else {
            "host.copy_from"
        };
        self.run_transfers(
            verb,
            label,
            vec![Job {
                method,
                params,
                name: file,
            }],
        );
    }

    fn run_transfers(&mut self, verb: &'static str, host: String, jobs: Vec<Job>) {
        if self.transfer.is_some() {
            self.failed(
                "Couldn't start the transfer",
                "A transfer is already running. Cancel it from the command palette first",
            );
            return;
        }
        let host_label = host.clone();
        let of = jobs.len();
        let work = move |call: &mut dyn FnMut(&str, Value) -> backend::CallResult,
                         send: &dyn Fn(Step)| {
            let mut report = Report {
                verb,
                host: host_label,
                done: vec![],
                failed: None,
                cancelled: None,
            };
            for (index, mut job) in jobs.into_iter().enumerate() {
                let id = format!(
                    "w{}-{index}",
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis())
                );
                job.params["transfer_id"] = json!(id);
                job.params["local_confirmed"] = json!(true);
                let host_id = job.params["host_id"].as_str().unwrap_or("").to_owned();
                send(Step::Started {
                    id,
                    host_id,
                    verb,
                    name: job.name.clone(),
                    index,
                    of,
                });
                match call(job.method, job.params) {
                    Ok(v) if v["cancelled"] == true => {
                        report.cancelled = Some(job.name);
                        break;
                    }
                    Ok(_) => report.done.push(job.name),
                    Err(e) => {
                        report.failed = Some((job.name, e.code, e.message));
                        break;
                    }
                }
            }
            send(Step::Finished(report));
        };
        let started = if let Some(proxy) = self.proxy.clone() {
            if self.transfer_dispatch.is_none() {
                self.transfer_dispatch = Dispatch::start(self.rt.clone(), "window-transfers");
            }
            self.transfer_dispatch.as_ref().is_some_and(|queue| {
                queue.submit(move |worker| {
                    work(&mut |m, p| worker.call(m, p), &|s| {
                        let _ = proxy.send_event(UserEvent::Transfer(s));
                    });
                })
            })
        } else {
            // No event loop (the snapshot tool): run it here, in order.
            let rt = self.rt.clone();
            let steps = std::cell::RefCell::new(Vec::new());
            work(&mut |m, p| rt.call(m, p), &|s| steps.borrow_mut().push(s));
            for s in steps.into_inner() {
                self.transfer_step(s);
            }
            return;
        };
        if !started {
            return self.failed("Couldn't start the transfer", "The transfer queue is full");
        }
        self.transfer = Some(Live {
            host_id: String::new(),
            id: String::new(),
            verb,
            name: String::new(),
            index: 0,
            of,
            bytes: 0,
            total: 0,
        });
        self.confirm(format!(
            "{verb} {}. Cancel Transfer in the command palette stops it",
            super::panels::plain(&host, 48)
        ));
    }

    pub(super) fn transfer_step(&mut self, step: Step) {
        match step {
            Step::Started {
                id,
                host_id,
                verb,
                name,
                index,
                of,
            } => {
                if let Some(live) = &mut self.transfer {
                    live.id = id;
                    live.host_id = host_id;
                    live.verb = verb;
                    live.name = name;
                    live.index = index;
                    live.of = of;
                    live.bytes = 0;
                    live.total = 0;
                }
            }
            Step::Finished(report) => {
                self.transfer = None;
                let host = super::panels::plain(&report.host, 48);
                let past = if report.verb == "Uploading" {
                    "Uploaded"
                } else {
                    "Downloaded"
                };
                if let Some((name, code, message)) = &report.failed {
                    let action = if report.verb == "Uploading" {
                        "host.copy_to"
                    } else {
                        "host.copy_from"
                    };
                    self.fail(action, code, &format!("{name}: {message}"));
                } else if let Some(name) = &report.cancelled {
                    self.confirm(format!(
                        "Stopped {name}. The partial file stays; run it again to resume"
                    ));
                } else if let [one] = report.done.as_slice() {
                    self.confirm(format!("{past} {one} ({host}), checksum verified"));
                } else if !report.done.is_empty() {
                    self.confirm(format!(
                        "{past} {} files ({host}), checksums verified",
                        report.done.len()
                    ));
                }
                self.force_dirty = true;
            }
        }
    }

    /// Core's progress for the running transfer.
    pub(super) fn transfer_event(&mut self, event: &Value) {
        let Some(live) = &mut self.transfer else {
            return;
        };
        if event["payload"]["transfer_id"] == live.id.as_str() {
            live.bytes = event["payload"]["bytes"].as_u64().unwrap_or(0);
            live.total = event["payload"]["total"].as_u64().unwrap_or(0);
        }
    }

    /// The palette's rows for transfers: Download from the focused pane's host, and Cancel while
    /// one runs.
    pub(super) fn transfer_rows(&self) -> Vec<Value> {
        let mut rows = Vec::new();
        if let Some(live) = self.transfer.as_ref().filter(|l| !l.id.is_empty()) {
            let progress = if live.total > 0 {
                format!(" ({}%)", percent(live.bytes, live.total))
            } else {
                String::new()
            };
            let file = if live.of > 1 {
                format!("file {} of {}: {}", live.index + 1, live.of, live.name)
            } else {
                live.name.clone()
            };
            rows.push(super::palette_rows::local_row(
                if live.verb == "Uploading" {
                    "Cancel Upload"
                } else {
                    "Cancel Download"
                },
                &format!("{file}{progress}. The partial file stays, so repeating resumes."),
                "Connections",
                json!({"action": "host.copy_cancel",
                    "params": {"host_id": live.host_id, "transfer_id": live.id}}),
            ));
        }
        if let Some(row) = self.download_row(&self.focused) {
            rows.push(row);
        }
        rows
    }

    /// The saved host a pane runs on, when Core says it does.
    pub(super) fn transfer_host(&self, pane: &str) -> Option<super::connections::SavedLocation> {
        self.panels
            .pane_metadata(pane)
            .filter(|r| r.host.is_some() && !r.endpoint_unknown && !r.exited)
            .and_then(|r| r.saved_host.clone())
    }

    /// Opens the Download form for the host of `pane` (its context menu entry).
    pub(super) fn open_download(&mut self, pane: &str) {
        let Some(row) = self.download_row(pane) else {
            return;
        };
        self.set_overlay(Overlay::Palette);
        self.start_palette_action("host.copy_from".to_owned(), &row, false);
    }

    fn download_row(&self, pane: &str) -> Option<Value> {
        let saved = self.transfer_host(pane)?;
        let label = super::panels::plain(&saved.label, 64);
        let mut row = super::palette_rows::local_row(
            &format!("Download from {label}\u{2026}"),
            "Copy a file from this host to a folder here, with its checksum checked.",
            "Connections",
            Value::Null,
        );
        row.as_object_mut().map(|o| o.remove("run"));
        row["name"] = json!("host.copy_from");
        row["key"] = json!(format!("host.copy_from:{}", saved.id));
        row["keywords"] = json!(format!("Download from {label} download copy file scp get"));
        row["args"] = json!([
            {"name": "host_id", "type": "string", "required": true},
            {"name": "remote_path", "type": "string", "required": true},
            {"name": "folder", "type": "string", "kind": "folder"},
        ]);
        row["preset"] = json!({"host_id": saved.id});
        row["fields"] = json!(["folder"]);
        row["labels"] = json!({"remote_path": "File on the host", "folder": "Save in"});
        row["hints"] = json!({"remote_path": "/var/log/app.log or ~/notes.txt"});
        row["defaults"] = json!({"folder": downloads_dir()});
        row["submit"] = json!("Download");
        Some(row)
    }
}
