//! What a screen reader's press on a page or a tab reaches: the node keys, and the press itself.

use super::*;

/// What each line of [`accessible`] acts on; `None` for one that does nothing.
pub(in crate::app::cx) fn a11y_keys(app: &App, page: Page) -> Vec<Option<String>> {
    if page == Page::Kubernetes {
        return kube_page::a11y_keys(app);
    }
    let scope = Scope::Page(page);
    let mut keys = vec![None];
    keys.extend(scope_keys(app, &scope));
    keys
}

pub(super) fn scope_keys(app: &App, scope: &Scope) -> Vec<Option<String>> {
    let keys = spoken(app, scope).into_iter().map(|(_, cmd, _)| {
        let what = match cmd? {
            Cmd::ForwardMenu { host, row } => {
                format!("menu {host} {:?} {:?}", row.rule_id, row.forward_id)
            }
            Cmd::Edit { host, row, port } => {
                format!("edit {host} {:?} {:?} {port}", row.rule_id, row.forward_id)
            }
            cmd => format!("{cmd:?}"),
        };
        Some(format!("{scope:?} {what}"))
    });
    keys.collect()
}

/// The same, for [`host_tab_accessible`].
pub(in crate::app::cx) fn host_tab_keys(
    app: &App,
    host_id: &str,
    tab: &str,
) -> Vec<Option<String>> {
    entered_tab(app, host_id, tab).map_or_else(Vec::new, |scope| scope_keys(app, &scope))
}

/// A screen reader's press on a node of a page. False when it is not one.
pub(in crate::app::cx) fn accessible_click(app: &mut App, page: Page, node: u64) -> bool {
    // Up to the next range of ids that a records page has: no row is past reach.
    let Some(at) = node
        .checked_sub(PAGE_ID)
        .filter(|at| *at < super::super::view::SHEET_ID - PAGE_ID)
    else {
        return false;
    };
    if page == Page::Kubernetes {
        return kube_page::accessible_click(app, at as usize);
    }
    let scope = Scope::Page(page);
    let found = at
        .checked_sub(1)
        .and_then(|at| spoken(app, &scope).into_iter().nth(at as usize));
    if let Some((_, Some(cmd), _)) = found {
        let area = app.cx.pages.0.borrow().area;
        run(app, cmd, area);
    }
    true
}
