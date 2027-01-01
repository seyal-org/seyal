use super::*;

pub(super) fn page_items(sheet: &SettingsSheet, sections: &[Section]) -> Vec<Item> {
    if !sheet.query.is_empty() {
        let mut items = vec![Item::Card("Results".to_owned())];
        // A moved command whose name holds the query leads; the others follow the settings.
        let q = crate::app::form::fold(crate::app::form::trim_spaces(&sheet.query));
        let named = |f: &&Found| crate::app::form::fold(&f.title).contains(&q);
        items.extend(sheet.found.iter().filter(named).cloned().map(Item::Found));
        items.extend(
            sheet
                .model
                .result_rows(&sheet.results)
                .into_iter()
                .map(Item::Row),
        );
        items.extend(
            sheet
                .found
                .iter()
                .filter(|f| !named(f))
                .cloned()
                .map(Item::Found),
        );
        if items.len() == 1 {
            items.clear();
        }
        return items;
    }
    sections.get(sheet.section).map_or_else(Vec::new, |sec| {
        sheet.model.section_items(
            &sec.id,
            &PageData {
                integrations: &sheet.integrations,
                bindings: &sheet.bindings,
                key_problems: &sheet.key_problems,
                filter: &sheet.binding_filter,
                loading: sheet.page_loading,
                theme_override: sheet.theme_override.as_deref(),
                homes: Some(&sheet.homes),
            },
        )
    })
}

pub(super) fn item_height(
    sheet: &SettingsSheet,
    item: &Item,
    width: f32,
    config_saves: bool,
) -> f32 {
    match item {
        Item::Card(title) if title.is_empty() => TITLE_H * 0.4,
        Item::Card(_) => TITLE_H,
        Item::Row(row) => row_layout(sheet, row, width, config_saves).height,
        Item::Action { help, .. } | Item::Link { help, .. } => plain_height(help, width),
        Item::Detected(names, _) => detected_height(names, width),
        Item::KeyLookup => super::super::key_lookup::HEIGHT,
        Item::BindingFilter => 56.0,
        Item::Binding(_) => MIN_ROW,
        Item::Choice(_) => CHOICE_H,
        Item::AgentStatus(hooks, _) => agent_status_height(hooks, width),
        Item::Found(f) => plain_height(&f.help, width),
        Item::Preview(p) => preview_height(*p),
        Item::Note(text) => 14.0 + wrap(text, 12.5, width, 3).len() as f32 * 18.0,
    }
}
