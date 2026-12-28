//! Bounded off-window-thread calls for selected run detail and actions.

use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum RunIoOperation {
    Open { live: bool },
    Update,
    Timeline { after: u64 },
    Reply { turn: Option<u64> },
    ReplyHistory,
    Refresh { worktree: usize },
    Changes { worktree: usize },
    Pin { pinned: bool },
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
        RunIoOperation::Reply { turn } => {
            call(&mut conn, "run.reply", json!({"run_id":run_id,"turn":turn}))
        }
        RunIoOperation::ReplyHistory => reply_history(&run_id, |after, limit| {
            call(
                &mut conn,
                "run.timeline",
                json!({"run_id":run_id,"after":after,"limit":limit}),
            )
        }),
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

fn reply_history(run_id: &str, mut page_call: impl FnMut(u64, usize) -> Value) -> Value {
    const PAGE_LIMIT: usize = 128;
    const PAGE_CAP: usize = 4;
    const EVENT_CAP: usize = 256;
    let mut after = 0u64;
    let mut items = Vec::new();
    let mut gap = false;
    let mut interior_gap = false;
    let mut complete = false;
    for page_index in 0..PAGE_CAP {
        let page = page_call(after, PAGE_LIMIT);
        if page.get("error").is_some() {
            return page;
        }
        if page["run_id"].as_str() != Some(run_id) {
            return json!({"error":"stale","message":"timeline page did not match the selected run"});
        }
        if page["gap"] == true {
            if page_index == 0 {
                gap = true;
            } else {
                interior_gap = true;
            }
        }
        let page_items = page["items"].as_array().cloned().unwrap_or_default();
        if page_items.len() > PAGE_LIMIT {
            return json!({"error":"limit","message":"timeline page exceeded its event bound"});
        }
        let mut previous = after;
        for item in &page_items {
            let Some(seq) = item["seq"].as_u64() else {
                return json!({"error":"stale","message":"timeline page sequence was missing"});
            };
            if seq <= previous {
                return json!({"error":"stale","message":"timeline page sequence did not advance"});
            }
            previous = seq;
        }
        let next = page["next"].as_u64().unwrap_or(after);
        let more = page["more"] == true;
        if !page_items.is_empty() && next != previous {
            return json!({"error":"stale","message":"timeline cursor did not match its page"});
        }
        if more && (next <= after || page_items.is_empty()) {
            return json!({"error":"stale","message":"timeline cursor did not advance"});
        }
        let room = EVENT_CAP.saturating_sub(items.len());
        items.extend(page_items.into_iter().take(room));
        after = next;
        if !more {
            complete = true;
            break;
        }
        if items.len() == EVENT_CAP {
            break;
        }
    }
    json!({"run_id":run_id,"items":items,"complete":complete,"gap":gap,"interior_gap":interior_gap})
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

    #[test]
    fn reply_history_walks_pages_to_latest_and_keeps_numeric_generations() {
        let events = (1..=65)
            .flat_map(|generation| {
                [
                    json!({"seq":generation * 2 - 1,"kind":"prompt","source":"reported","data":{"generation":generation,"text_retained":true,"text":format!("prompt {generation}")}}),
                    json!({"seq":generation * 2,"kind":"turn_ended","source":"reported","data":{"generation":generation,"state":"idle","stop_reason":"end_turn","settled":true}}),
                ]
            })
            .collect::<Vec<_>>();
        let mut calls = Vec::new();
        let history = reply_history("run-history-pages", |after, limit| {
            calls.push((after, limit));
            let page = events
                .iter()
                .filter(|event| event["seq"].as_u64().is_some_and(|seq| seq > after))
                .take(limit)
                .cloned()
                .collect::<Vec<_>>();
            let next = page
                .last()
                .and_then(|event| event["seq"].as_u64())
                .unwrap_or(after);
            let more = events
                .iter()
                .any(|event| event["seq"].as_u64().is_some_and(|seq| seq > next));
            json!({"run_id":"run-history-pages","items":page,"next":next,"more":more,"gap":false})
        });
        assert_eq!(calls, [(0, 128), (128, 128)]);
        assert_eq!(history["complete"], true);
        let items = history["items"].as_array().unwrap();
        assert_eq!(items.len(), 130);
        let turns = super::super::run_reply::retained_reply_turns(items);
        assert_eq!(turns.len(), 65);
        assert_eq!(turns.first().map(|turn| turn.generation), Some(1));
        assert_eq!(turns.last().map(|turn| turn.generation), Some(65));
    }

    #[test]
    fn reply_history_refuses_foreign_or_nonadvancing_pages() {
        let foreign = reply_history(
            "run-a",
            |_, _| json!({"run_id":"run-b","items":[],"next":0,"more":false}),
        );
        assert_eq!(foreign["error"], "stale");
        let stalled = reply_history(
            "run-a",
            |_, _| json!({"run_id":"run-a","items":[{"seq":1}],"next":0,"more":true}),
        );
        assert_eq!(stalled["error"], "stale");
    }

    #[test]
    fn reply_history_separates_leading_truncation_from_an_interior_gap() {
        let leading = reply_history("run-leading-gap", |after, _| {
            let seq = after + 2;
            let first = after == 0;
            json!({
                "run_id":"run-leading-gap",
                "items":[{"seq":seq,"kind":"turn_ended","source":"reported","data":{"generation":seq,"stop_reason":"end_turn","settled":true}}],
                "next":seq,
                "more":!first,
                "gap":first
            })
        });
        assert_eq!(leading["complete"], true);
        assert_eq!(leading["gap"], true);
        assert_eq!(leading["interior_gap"], false);

        let interior = reply_history("run-interior-gap", |after, _| {
            let seq = after + 1;
            json!({
                "run_id":"run-interior-gap",
                "items":[{"seq":seq,"kind":"turn_ended","source":"reported","data":{"generation":seq,"stop_reason":"end_turn","settled":true}}],
                "next":seq,
                "more":after == 0,
                "gap":after != 0
            })
        });
        assert_eq!(interior["complete"], true);
        assert_eq!(interior["gap"], false);
        assert_eq!(interior["interior_gap"], true);
    }

    #[test]
    fn reply_history_keeps_all_contiguous_turns_after_a_leading_gap_at_its_bound() {
        let events = (1..=256)
            .map(|seq| {
                if seq % 3 == 0 {
                    json!({"seq":seq,"kind":"turn_ended","source":"reported","data":{"generation":seq / 3,"state":"idle","stop_reason":"end_turn","settled":true}})
                } else {
                    json!({"seq":seq,"kind":"tool","source":"reported","data":{}})
                }
            })
            .collect::<Vec<_>>();
        let mut calls = 0;
        let history = reply_history("run-leading-retained", |after, _| {
            calls += 1;
            let page = events
                .iter()
                .filter(|event| event["seq"].as_u64().is_some_and(|seq| seq > after))
                .take(64)
                .cloned()
                .collect::<Vec<_>>();
            let next = page.last().unwrap()["seq"].as_u64().unwrap();
            json!({
                "run_id":"run-leading-retained",
                "items":page,
                "next":next,
                "more":next < 256,
                "gap":after == 0
            })
        });
        let turns =
            super::super::run_reply::retained_reply_turns(history["items"].as_array().unwrap());
        assert_eq!(calls, 4);
        assert_eq!(history["complete"], true);
        assert_eq!(history["gap"], true);
        assert_eq!(history["interior_gap"], false);
        assert_eq!(turns.len(), 85);
        assert_eq!(turns.first().map(|turn| turn.generation), Some(1));
        assert_eq!(turns.last().map(|turn| turn.generation), Some(85));
    }

    #[test]
    fn reply_history_stops_at_its_page_bound_during_churn() {
        let mut calls = 0;
        let history = reply_history("run-churn", |after, _| {
            calls += 1;
            let next = after + 1;
            json!({
                "run_id":"run-churn",
                "items":[{"seq":next,"kind":"turn_ended","source":"reported","data":{"generation":next,"stop_reason":"end_turn","settled":true}}],
                "next":next,
                "more":true,
                "gap":false
            })
        });
        assert_eq!(calls, 4);
        assert_eq!(history["complete"], false);
        assert_eq!(history["items"].as_array().unwrap().len(), 4);
    }
}
