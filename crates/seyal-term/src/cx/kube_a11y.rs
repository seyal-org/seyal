//! The Kubernetes page as a screen reader is told it.

use super::*;

/// What a press on a node does.
#[derive(Clone, Debug, PartialEq)]
enum Node {
    None,
    Context(String),
    Namespace,
    NamespaceChoices,
    NamespaceOption(namespaces::Choice),
    Open,
    Load,
    Filter(bool),
    Pod(usize, Option<Act>),
}

fn nodes(app: &App) -> Vec<(Node, String, bool)> {
    let mut out = vec![(Node::None, "Kubernetes, heading".to_owned(), false)];
    let listed = app.cx.kube.0.borrow().contexts.clone();
    let mut say = |node: Node, words: String, on: bool| out.push((node, words, on));
    let Some(listed) = listed else {
        say(Node::None, READING.to_owned(), false);
        return out;
    };
    if listed.is_empty() {
        say(
            Node::None,
            format!("{}. {NONE_DETAIL}", none_title(app)),
            false,
        );
        return out;
    }
    let labels = labels(app);
    let here = selected(app);
    let (focus, pod) = {
        let s = app.cx.kube.0.borrow();
        (s.focus, s.pod)
    };
    for (words, _) in notices(app) {
        say(Node::None, words, false);
    }
    say(Node::None, format!("{CAPTION}, list"), false);
    for context in shown(app) {
        if let Some(why) = &context.unusable {
            say(
                Node::None,
                format!("{}, cannot be used: {why}", context.name),
                false,
            );
            continue;
        }
        let mut words = format!("{}, namespace {}", context.name, own_namespace(&context));
        if let Some(tag) = tag_of(&labels, &context.name) {
            words.push_str(&format!(", {}", tag.words()));
        }
        if context.current {
            words.push_str(", your default");
        }
        let on = here.as_ref().is_some_and(|c| c.name == context.name);
        say(
            Node::Context(context.name.clone()),
            words,
            on && focus == Focus::List,
        );
    }
    if shown(app).is_empty() {
        say(Node::None, NO_MATCH.to_owned(), false);
    }
    let Some(context) = here else {
        return out;
    };
    let value = namespace(app, &context);
    let mut field = format!("Namespace, text field: {value}");
    if let Some(why) = app.cx.kube.0.borrow().error {
        field = format!("Namespace, invalid. {why}");
    }
    let lit = app.cx.kube.0.borrow().suggesting.clone();
    say(
        Node::Namespace,
        field,
        focus == Focus::Namespace && lit.is_none(),
    );
    let picker = if lit.is_some() {
        "expanded"
    } else {
        "collapsed"
    };
    say(
        Node::NamespaceChoices,
        format!("Choose namespace, button, {picker}"),
        false,
    );
    if let Some(status) = namespaces::status(app, &context) {
        say(Node::None, status, false);
    }
    if let Some(lit) = lit {
        for (choice, hint) in namespaces::choices(app, &context) {
            let label = choice.label();
            let words = if choice == namespaces::Choice::Lookup {
                format!("{label}, button")
            } else if hint.is_empty() {
                format!("{label}, namespace option")
            } else {
                format!("{label}, namespace option, {hint}")
            };
            let on = lit == choice;
            say(Node::NamespaceOption(choice), words, on);
        }
    }
    say(Node::Open, OPEN_SHELL.to_owned(), focus == Focus::Open);
    say(Node::None, open_words(app, &context), false);
    let pods = shown_pods(app, &context);
    let read = match &pods {
        Shown::Listed(read) => Some(read),
        _ => None,
    };
    say(Node::None, format!("{}, heading", heading(read)), false);
    let label = if last_read(app, &context).is_some() {
        REFRESH
    } else {
        SHOW_PODS
    };
    say(Node::Load, label.to_owned(), focus == Focus::Load);
    if let Some((all, problems)) = pod_counts(app, &context).filter(|(all, _)| *all > 0) {
        let only = app.cx.kube.0.borrow().problems_only;
        for (k, words) in filter_words(all, problems).into_iter().enumerate() {
            let state = if only == (k == 1) { ", selected" } else { "" };
            say(
                Node::Filter(k == 1),
                format!("{words}, button{state}"),
                focus == Focus::Filter && only == (k == 1),
            );
        }
    }
    match &pods {
        Shown::Reading => say(Node::None, READING_PODS.to_owned(), false),
        Shown::Failed(why) => say(Node::None, why.clone(), false),
        Shown::NotAsked => say(Node::None, LOOK.to_owned(), false),
        Shown::Listed(p) if p.rows.is_empty() => {
            say(
                Node::None,
                empty_list(p, app.cx.kube.0.borrow().problems_only),
                false,
            );
        }
        Shown::Listed(_) => {}
    }
    let Some(read) = read else {
        return out;
    };
    for (i, row) in read.rows.iter().enumerate() {
        let words = format!("{}, {}", row.name, pod_line(row).replace(" \u{b7}", ","));
        let lit = i == pod && matches!(focus, Focus::Pods(_));
        say(Node::Pod(i, None), words, lit);
        if i == pod {
            for (k, act) in pods::ACTS.iter().enumerate() {
                let label = act.label().trim_end_matches('\u{2026}');
                say(
                    Node::Pod(i, Some(*act)),
                    format!("{label}: {}", row.name),
                    focus == Focus::Pods(k),
                );
            }
        }
    }
    if read.omitted > 0 {
        say(Node::None, omitted_words(read.omitted), false);
    }
    out
}

pub(in crate::app) fn accessible(app: &App, _page: Page) -> Vec<(u64, String, bool)> {
    follow_search(app);
    nodes(app)
        .into_iter()
        .map(|(_, words, on)| (0, words, on))
        .collect()
}

/// What each node of [`accessible`] acts on: the context, or the pod by its name.
pub(in crate::app) fn keys(app: &App) -> Vec<Option<String>> {
    let nodes = nodes(app);
    let here = selected(app);
    let context = here.as_ref().map_or("", |c| c.name.as_str());
    let pods = here.as_ref().and_then(|c| listed(app, c));
    let keys = nodes.into_iter().map(|(node, ..)| {
        let what = match node {
            Node::None => return None,
            Node::Context(name) => format!("context {name}"),
            Node::Pod(i, act) => {
                let read = pods.as_ref()?;
                let pod = read.rows.get(i)?;
                format!("{context} pod {}/{} {act:?}", read.namespace, pod.name)
            }
            node => format!("{context} {node:?}"),
        };
        Some(format!("kube {what}"))
    });
    keys.collect()
}

/// A screen reader's press on the `at`th node of [`accessible`].
pub(in crate::app) fn accessible_click(app: &mut App, at: usize) -> bool {
    let Some((node, ..)) = nodes(app).into_iter().nth(at) else {
        return true;
    };
    match node {
        Node::None => return true,
        Node::Context(name) => {
            choose(app, &name);
            focus_on(app, Focus::List);
        }
        Node::Namespace => focus_on(app, Focus::Namespace),
        Node::NamespaceChoices => namespaces::toggle(app),
        Node::NamespaceOption(choice) => namespaces::activate(app, Some(choice)),
        Node::Open => open_shell(app, false),
        Node::Load => load(app),
        Node::Filter(only) => {
            focus_on(app, Focus::Filter);
            set_filter(app, only);
        }
        Node::Pod(i, act) => {
            app.cx.kube.0.borrow_mut().pod = i;
            focus_on(app, Focus::Pods(0));
            if let Some(act) = act {
                run(app, act, false);
            }
        }
    }
    redraw(app);
    true
}
