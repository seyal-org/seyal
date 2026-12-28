//! The environment labels of the Kubernetes page's contexts, read by the window's worker.

use super::*;

pub(super) fn labels(app: &App) -> Vec<(String, EnvTag)> {
    app.cx.kube.0.borrow().labels.clone().unwrap_or_default()
}

/// Asks for the environment labels while the page is up and they were not read, off the drawing
/// path: the page draws without them until the answer.
pub(in crate::app::cx) fn refresh(app: &mut App) {
    let up = app.overlay == Overlay::ConnectionsView || app.cx_is_under();
    if !up || app.cx.view.page != Page::Kubernetes {
        return;
    }
    let n = super::super::requests::next();
    {
        let mut state = app.cx.kube.0.borrow_mut();
        let held = state.labels_retry.is_some_and(|at| at > Instant::now());
        if state.labels.is_some() || state.labels_out.is_some() || held {
            return;
        }
        state.labels_out = Some(n);
    }
    let asked = super::super::requests::tag("kube-labels", n);
    #[cfg(test)]
    {
        let reply = app
            .cx
            .kube
            .0
            .borrow_mut()
            .stub
            .as_mut()
            .map(|stub| stub.call("connections.environments", json!({})));
        if let Some(reply) = reply {
            let mut reply =
                reply.unwrap_or_else(|e| json!({"error": {"code": e.code, "message": e.message}}));
            super::super::requests::attach(&mut reply, &asked);
            take_labels(app, &reply);
            return;
        }
    }
    app.launch_asked("connections.environments".to_owned(), json!({}), asked);
}

/// A read of the labels that failed is due again.
pub(in crate::app::cx) fn tick(app: &mut App, now: Instant) -> Option<Instant> {
    let due = app.cx.kube.0.borrow().labels_retry?;
    if due > now {
        return Some(due);
    }
    app.cx.kube.0.borrow_mut().labels_retry = None;
    app.force_dirty = true;
    None
}

/// True when the reply is this page's read of the labels.
pub(super) fn take_labels(app: &mut App, reply: &Value) -> bool {
    let asked = super::super::requests::asked(reply);
    if asked["owner"] != "kube-labels" {
        return false;
    }
    let mut state = app.cx.kube.0.borrow_mut();
    if state.labels_out != asked["n"].as_u64() {
        return true;
    }
    state.labels_out = None;
    if let Some(error) = reply.get("error") {
        let message = panels::plain(error["message"].as_str().unwrap_or(""), 200);
        state.labels_problem = Some(format!("Could not read the environment labels: {message}"));
        state.labels_retry = Some(Instant::now() + super::super::READ_RETRY);
    } else {
        let labels = reply["labels"]
            .as_array()
            .into_iter()
            .flatten()
            .take(32)
            .filter_map(|label| Some((label, environment_tag::parse(label)?)))
            .flat_map(|(label, tag)| {
                let contexts = label["contexts"].as_array().into_iter().flatten();
                contexts
                    .filter_map(Value::as_str)
                    .map(move |c| (crate::app::panels::name(c), tag.clone()))
            })
            .collect();
        state.labels = Some(labels);
        state.labels_problem = None;
    }
    drop(state);
    app.force_dirty = true;
    true
}
