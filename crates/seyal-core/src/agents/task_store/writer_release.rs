use serde_json::{Value, json};

use super::is_terminal;

pub(super) fn record_holds_writer(record: &Value) -> bool {
    if !record["close_pending"].is_null() || record["writer_stop_pending"].is_object() {
        return true;
    }
    let release_matches = record["writer_release"]["confirmed"] == true
        && record["writer_release"]["session"] == record["child_session"]
        && record["writer_release"]["run_id"] == record["run_id"]
        && record["writer_release"]["submission"] == record["submission"];
    if release_matches {
        return false;
    }
    if matches!(
        record["status"].as_str(),
        Some("done" | "dependency_failed")
    ) && record["admission_pending"] != true
        && record["delivery"] != "uncertain"
        && record["launch_claimed"] != true
    {
        return false;
    }
    record["writer_held"].as_bool().unwrap_or_else(|| {
        record["access_read"] != true
            && record["delivery"] != "not_sent"
            && !matches!(
                record["status"].as_str(),
                Some("done" | "dependency_failed")
            )
            && record["cancel"]["confirmed"] != true
            && !record["cancel"]["order"].as_array().is_some_and(|order| {
                order.iter().any(|item| {
                    item["agent"] == record["child"]
                        && item["confirmed"] == true
                        && item["tasks"]
                            .as_array()
                            .is_some_and(|tasks| tasks.iter().any(|task| task == &record["id"]))
                })
            })
    })
}

pub(super) fn close_items(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_else(|| {
        value
            .as_object()
            .map(|_| vec![value.clone()])
            .unwrap_or_default()
    })
}

pub(super) fn has_close(value: &Value, role: &str, session: &str) -> bool {
    close_items(value)
        .iter()
        .any(|item| item["role"] == role && item["session"] == session)
}

pub(super) fn remove_close(value: &Value, role: &str, session: &str) -> Option<Value> {
    let items = close_items(value)
        .into_iter()
        .filter(|item| item["role"] != role || item["session"] != session)
        .collect::<Vec<_>>();
    match items.len() {
        0 => None,
        1 => items.into_iter().next(),
        _ => Some(Value::Array(items)),
    }
}

pub(super) fn append_close(value: &Value, item: Value) -> Value {
    let mut items = close_items(value);
    if !items.contains(&item) {
        items.push(item);
    }
    match items.len() {
        1 => items.pop().unwrap_or(Value::Null),
        _ => Value::Array(items),
    }
}

pub(super) fn mark_close_confirmed(
    value: &Value,
    session: &str,
    run_id: &str,
    submission: u64,
) -> Value {
    let mut items = close_items(value);
    for item in &mut items {
        if item["role"] == "child"
            && item["session"] == session
            && item["run_id"] == run_id
            && item["submission"] == submission
        {
            item["confirmed_stop"] = json!(true);
        }
    }
    match items.len() {
        0 => Value::Null,
        1 => items.into_iter().next().unwrap_or(Value::Null),
        _ => Value::Array(items),
    }
}

pub(super) fn apply_writer_release(record: &mut Value, release: &WriterRelease) -> bool {
    match release {
        WriterRelease::CancelledLaunch => {
            if record["status"] != "cancelled" || record["launch_claimed"] != true {
                return false;
            }
            record["delivery"] = json!("not_sent");
            record["admission_pending"] = json!(false);
            record["writer_held"] = json!(false);
            record["cancel"]["confirmed"] = json!(true);
            record["cancel"]["why"] = json!("launch cleanup was confirmed");
            true
        }
        WriterRelease::ConfirmedProviderStop {
            session,
            run_id,
            submission,
        } => {
            if record["child_session"] != *session
                || record["run_id"] != *run_id
                || record["admission_pending"] == true
                || record["launch_claimed"] == true
            {
                return false;
            }
            if record["submission"].is_null() {
                let pending = json!({
                    "confirmed":true,"session":session,"run_id":run_id,"submission":submission
                });
                if record["writer_stop_pending"].is_object()
                    && record["writer_stop_pending"] != pending
                {
                    return false;
                }
                record["writer_stop_pending"] = pending;
                return true;
            }
            if record["submission"] != *submission {
                return false;
            }
            let receipt =
                json!({"confirmed":true,"session":session,"run_id":run_id,"submission":submission});
            record["writer_held"] = json!(false);
            record["writer_release"] = receipt;
            record["writer_stop_pending"] = Value::Null;
            record["close_receipt"] =
                mark_close_confirmed(&record["close_receipt"], session, run_id, *submission);
            true
        }
        WriterRelease::ObservedProviderStop {
            session,
            run_id,
            submission,
        } => {
            if record["child_session"] != *session
                || record["run_id"] != *run_id
                || (!record["submission"].is_null() && record["submission"] != *submission)
                || record["admission_pending"] == true
                || record["launch_claimed"] == true
            {
                return false;
            }
            let pending = json!({
                "confirmed":true,"session":session,"run_id":run_id,"submission":submission
            });
            if record["writer_stop_pending"].is_object() && record["writer_stop_pending"] != pending
            {
                return false;
            }
            record["writer_stop_pending"] = pending;
            true
        }
        WriterRelease::AgentClosed { role, session } => {
            if !matches!(role.as_str(), "child" | "parent") {
                return false;
            }
            let child = role == "child";
            let closed_session = if child {
                &record["child_session"]
            } else {
                &record["parent_session"]
            };
            if closed_session != session {
                return false;
            }
            if !has_close(&record["close_pending"], role, session) {
                return close_items(&record["close_receipt"]).iter().any(|receipt| {
                    receipt["session"] == *session
                        && receipt["role"] == *role
                        && receipt["run_id"] == record["run_id"]
                        && receipt["submission"] == record["submission"]
                });
            }
            if record["status"] == "suspended"
                || !is_terminal(record["status"].as_str().unwrap_or(""))
            {
                record["status"] = json!("orphaned");
            }
            let no_effect = matches!(record["delivery"].as_str(), Some("queued" | "waiting"));
            let confirmed_stop = child
                && record["writer_release"]["confirmed"] == true
                && record["writer_release"]["session"] == *session
                && record["writer_release"]["run_id"] == record["run_id"]
                && record["writer_release"]["submission"] == record["submission"];
            if no_effect {
                record["delivery"] = json!(if child { "agent_gone" } else { "refused" });
            }
            if no_effect || confirmed_stop {
                record["writer_held"] = json!(false);
            }
            record["close_pending"] =
                remove_close(&record["close_pending"], role, session).unwrap_or(Value::Null);
            record["close_receipt"] = append_close(
                &record["close_receipt"],
                json!({"role":role,"session":session,"run_id":record["run_id"],"submission":record["submission"],"no_effect":no_effect,"confirmed_stop":confirmed_stop}),
            );
            true
        }
    }
}

pub(super) enum WriterRelease {
    CancelledLaunch,
    ConfirmedProviderStop {
        session: String,
        run_id: String,
        submission: u64,
    },
    ObservedProviderStop {
        session: String,
        run_id: String,
        submission: u64,
    },
    AgentClosed {
        role: String,
        session: String,
    },
}
