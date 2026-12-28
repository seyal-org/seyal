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

/// The context of `contexts` the search names: exactly, else the only one that does but for
/// upper and lower case.
pub(super) fn named<'a>(app: &App, contexts: &'a [Context]) -> Option<&'a Context> {
    let typed = crate::app::form::trim_spaces(app.cx_view_query());
    if typed.is_empty() {
        return None;
    }
    let folded = crate::app::form::fold(typed);
    contexts.iter().find(|c| c.name == typed).or_else(|| {
        let mut close = contexts
            .iter()
            .filter(|c| crate::app::form::fold(&c.name) == folded);
        close.next().filter(|_| close.next().is_none())
    })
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

/// The context the panel is about: the one chosen, else the one `connections.show` named, else
/// the current one, else the first.
pub(super) fn selected(app: &App) -> Option<Context> {
    if chosen_is_gone(&app.cx.kube.0.borrow()) {
        return None;
    }
    // An unusable context is listed and nothing more.
    let shown: Vec<Context> = shown(app)
        .into_iter()
        .filter(|c| c.unusable.is_none())
        .collect();
    let kept = app.cx.kube.0.borrow().selected.clone();
    let asked = app
        .cx
        .request
        .as_ref()
        .into_iter()
        .flat_map(|r| [r.group.as_deref(), r.text.as_deref()])
        .flatten()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    // The very name; else one `connections.show` passed that only one context's name equals but
    // for upper and lower case.
    let found = kept
        .iter()
        .chain(&asked)
        .find_map(|name| shown.iter().find(|c| c.name == *name))
        .or_else(|| {
            asked.iter().find_map(|name| {
                let lower = name.to_ascii_lowercase();
                let mut close = shown
                    .iter()
                    .filter(|c| c.name.to_ascii_lowercase() == lower);
                close.next().filter(|_| close.next().is_none())
            })
        });
    found
        .or_else(|| named(app, &shown))
        .or_else(|| shown.iter().find(|c| c.current))
        .or_else(|| shown.first())
        .cloned()
}
