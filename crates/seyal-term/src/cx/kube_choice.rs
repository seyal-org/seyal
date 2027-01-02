//! Which context the Kubernetes page is about: what the search leaves, and what is chosen.

use super::*;

/// The contexts the search leaves, in kubeconfig order but for an exact name.
pub(super) fn shown(app: &App) -> Vec<Context> {
    let typed = crate::app::form::trim_spaces(app.cx_view_query());
    let query = crate::app::form::fold(typed);
    let state = app.cx.kube.0.borrow();
    let mut out: Vec<Context> = state
        .contexts
        .iter()
        .flatten()
        .filter(|c| {
            [Some(&c.name), c.cluster.as_ref(), c.namespace.as_ref()]
                .into_iter()
                .flatten()
                .any(|word| crate::app::form::fold(word).contains(&query))
        })
        .cloned()
        .collect();
    // An exact name is first; then one that only differs in case.
    out.sort_by_key(|c| (c.name != typed, crate::app::form::fold(&c.name) != query));
    out
}

/// The chosen context no longer exists: nothing else is taken for it.
pub(super) fn chosen_is_gone(state: &Inner) -> bool {
    let contexts = state.contexts.iter().flatten();
    state.selected.as_ref().is_some_and(|name| {
        !contexts
            .filter(|c| c.unusable.is_none())
            .any(|c| c.name == *name)
    })
}

/// The namespace a context starts with.
pub(super) fn own_namespace(context: &Context) -> &str {
    context
        .namespace
        .as_deref()
        .filter(|n| pods::namespace_ok(n))
        .unwrap_or("default")
}

/// A chosen or requested context owns the detail, even when it cannot be used. A search or an
/// ordinary opening can choose a default before a row has been picked.
pub(super) fn selected(app: &App) -> Option<Context> {
    let state = app.cx.kube.0.borrow();
    if chosen_is_gone(&state) {
        return None;
    }
    let kept = state.selected.clone();
    drop(state);
    let shown = shown(app);
    let mut usable = shown.iter().filter(|context| context.unusable.is_none());
    if let Some(context) = kept
        .as_deref()
        .and_then(|name| usable.clone().find(|context| context.name == name))
    {
        return Some(context.clone());
    }
    if !crate::app::form::trim_spaces(app.cx_view_query()).is_empty() {
        return usable.next().cloned();
    }
    // A context name that was refused (control characters) is no reason to pick another one.
    if app.cx.request.as_ref().is_some_and(|request| {
        request.page.as_deref() == Some("kubernetes") && request.refused.is_some()
    }) {
        return None;
    }
    if let Some(name) = app
        .cx
        .request
        .as_ref()
        .filter(|request| request.page.as_deref() == Some("kubernetes"))
        .and_then(|request| request.text.as_deref())
    {
        let exact = shown.iter().find(|context| context.name == name);
        let matched = exact.or_else(|| {
            let mut close = shown
                .iter()
                .filter(|context| context.name.eq_ignore_ascii_case(name));
            close.next().filter(|_| close.next().is_none())
        });
        return matched
            .filter(|context| context.unusable.is_none())
            .cloned();
    }
    usable
        .clone()
        .find(|context| context.current)
        .or_else(|| usable.next())
        .cloned()
}
