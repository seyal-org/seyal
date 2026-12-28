//! Bounded off-window-thread calls for selected run detail and actions.

use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum RunIoOperation {
    Open { live: bool },
    Update,
    Timeline { after: u64 },
    Reply,
    Refresh { worktree: usize },
    Changes { worktree: usize },
    Pin { pinned: bool },
    Task { task_id: String },
    Approval { request_id: String },
    Export,
    PrunePreview,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct RunIoTicket {
    pub id: u64,
    pub connection_epoch: u64,
    pub run_id: String,
    pub checkout: String,
    pub tab: String,
    pub pane: String,
    pub activity_view: bool,
    pub view_generation: u64,
    pub cursor: Option<u64>,
    pub operation: RunIoOperation,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct RunIoReply {
    pub ticket: RunIoTicket,
    pub result: Value,
}

fn export_page_matches(result: &Value, run_id: &str) -> bool {
    result["run_id"] == run_id
        && (result["partial"] != true
            || (result["next"]["root_run_id"] == run_id
                && result["next"]["run_id"].as_str().is_some()
                && result["next"]["snapshot"].as_str().is_some()))
}

pub(super) fn perform(rt: &crate::app::backend::Backend, ticket: RunIoTicket) -> RunIoReply {
    let mut conn = None;
    let call = |conn: &mut Option<seyal_client::Client>, method: &str, params: Value| {
        rt.call_background_with(conn, method, params)
            .unwrap_or_else(|error| json!({"error":error.code,"message":error.message}))
    };
    let run_id = ticket.run_id.clone();
    let result = match &ticket.operation {
        RunIoOperation::Open { live } => {
            let run = call(&mut conn, "run.get", json!({"run_id":run_id}));
            if run.get("error").is_some() {
                json!({"run":run})
            } else {
                let timeline = call(
                    &mut conn,
                    "run.timeline",
                    json!({"run_id":run_id,"limit":64}),
                );
                let agent = if *live {
                    let name = run["agent"].as_str().unwrap_or("");
                    let agent = call(&mut conn, "agent.get", json!({"agent":name}));
                    if exact_agent_for_run(&run, &agent) {
                        agent
                    } else {
                        Value::Null
                    }
                } else {
                    Value::Null
                };
                let requests = call(
                    &mut conn,
                    "request.list",
                    json!({"status":"pending","limit":128}),
                );
                json!({"run":run,"timeline":timeline,"agent":agent,"requests":requests})
            }
        }
        RunIoOperation::Update => {
            let run = call(&mut conn, "run.get", json!({"run_id":run_id}));
            if run.get("error").is_some() {
                json!({"run":run})
            } else {
                let agent = call(&mut conn, "agent.get", json!({"agent":run["agent"]}));
                let exact = exact_agent_for_run(&run, &agent);
                let requests = call(
                    &mut conn,
                    "request.list",
                    json!({"status":"pending","limit":128}),
                );
                json!({
                    "run":run,
                    "agent":if exact { agent } else { Value::Null },
                    "requests":requests,
                })
            }
        }
        RunIoOperation::Timeline { after } => call(
            &mut conn,
            "run.timeline",
            json!({"run_id":run_id,"after":after,"limit":64}),
        ),
        RunIoOperation::Reply => call(&mut conn, "run.reply", json!({"run_id":run_id})),
        RunIoOperation::Refresh { worktree } => {
            let run = call(&mut conn, "run.scan", json!({"run_id":run_id}));
            if run.get("error").is_some() {
                json!({"run":run})
            } else {
                let changes = call(
                    &mut conn,
                    "run.changes",
                    json!({"run_id":run_id,"worktree":worktree}),
                );
                json!({"run":run,"changes":changes})
            }
        }
        RunIoOperation::Changes { worktree } => call(
            &mut conn,
            "run.changes",
            json!({"run_id":run_id,"worktree":worktree}),
        ),
        RunIoOperation::Pin { pinned } => call(
            &mut conn,
            "run.pin",
            json!({"run_id":run_id,"pinned":pinned}),
        ),
        RunIoOperation::Task { task_id } => call(&mut conn, "task.get", json!({"id":task_id})),
        RunIoOperation::Approval { request_id: _ } => call(
            &mut conn,
            "request.list",
            json!({"status":"pending","limit":128}),
        ),
        RunIoOperation::Export => {
            const MAX_PAGES: usize = 16;
            let mut cursor = Value::Null;
            let mut markdown = String::new();
            let mut last = Value::Null;
            let mut pages = 0;
            let result = loop {
                pages += 1;
                let mut params = json!({"run_id":run_id,"format":"markdown","limit":128});
                if !cursor.is_null() {
                    params["cursor"] = cursor.clone();
                }
                let result = call(&mut conn, "run.export", params);
                if result.get("error").is_some() {
                    break result;
                }
                if !export_page_matches(&result, &run_id) {
                    break json!({"error":"stale","message":"run export page did not match the selected run"});
                }
                if let Some(text) = result["markdown"].as_str() {
                    if !markdown.is_empty() && !text.is_empty() {
                        markdown.push('\n');
                    }
                    markdown.push_str(text);
                }
                let partial = result["partial"] == true;
                cursor = result["next"].clone();
                last = result;
                if !partial || cursor.is_null() || pages >= MAX_PAGES {
                    break last.clone();
                }
            };
            if result.get("error").is_none() {
                last["markdown"] = json!(markdown);
                if last["partial"] == true {
                    last["next"] = cursor;
                }
                last
            } else {
                result
            }
        }
        RunIoOperation::PrunePreview => call(&mut conn, "run.prune", json!({"run_id":run_id})),
    };
    RunIoReply { ticket, result }
}

fn exact_agent_for_run(run: &Value, agent: &Value) -> bool {
    run["run_id"]
        .as_str()
        .is_some_and(|id| agent["run_id"] == id)
        && run["session"]
            .as_str()
            .is_some_and(|session| agent["session"] == session)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_update_accept_only_exact_live_run_session_pairs() {
        let run = json!({"run_id":"run-a","session":"session-a"});
        assert!(exact_agent_for_run(
            &run,
            &json!({"run_id":"run-a","session":"session-a"})
        ));
        assert!(!exact_agent_for_run(
            &run,
            &json!({"run_id":"run-b","session":"session-a"})
        ));
        assert!(!exact_agent_for_run(
            &run,
            &json!({"run_id":"run-a","session":"session-b"})
        ));
    }

    #[test]
    fn export_pages_keep_the_explicit_root_and_cursor_bound() {
        let page = json!({"run_id":"run-a","partial":true,"next":{"root_run_id":"run-a","run_id":"run-b","snapshot":"digest"}});
        assert!(export_page_matches(&page, "run-a"));
        assert!(!export_page_matches(&page, "run-b"));
        assert!(!export_page_matches(
            &json!({"run_id":"run-b","partial":false}),
            "run-a"
        ));
    }
}
