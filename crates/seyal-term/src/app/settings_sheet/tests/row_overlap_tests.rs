use super::*;

/// On every page, at a large and a small window, with and without setting names, from every
/// scroll position: no two rows share any space, every row stays inside the rows area, and
/// within a row the title, help, caption, controls and status line never share space.
#[test]
fn no_row_or_part_of_a_row_overlaps_another_on_any_page_or_size() {
    for size in [(1300u32, 820u32), (900, 600)] {
        let mut app = open();
        app.viewport_size = size;
        app.setup_layout();
        assert!(
            !app.key_bindings.is_empty(),
            "the Keyboard page needs bindings to list"
        );
        let sections = sheet(&app).model.sections();
        for (index, label) in sections.iter().map(|s| &s.label).enumerate() {
            for names in [false, true] {
                app.settings_activate(Target::Section(index));
                app.settings_sheet.as_mut().unwrap().show_names = names;
                for px in [0.0, 7.5, 31.0] {
                    let mut scroll = 0usize;
                    loop {
                        app.settings_sheet.as_mut().unwrap().scroll = scroll;
                        app.settings_sheet.as_mut().unwrap().scroll_px = px;
                        let built = app.settings_built().expect("sheet");
                        let at = format!(
                            "{label} at {size:?}, names {names}, scroll {scroll} + {px} px"
                        );
                        assert!(
                            built.visible > 0 || !built.row_rects.is_empty() || built.total == 0,
                            "{at}"
                        );
                        let area = built.rows_area;
                        for hit in built.hits.iter().filter(|h| h.target.in_rows()) {
                            assert!(
                                hit.rect[1] >= area[1] - 0.5
                                    && hit.rect[1] + hit.rect[3] <= area[1] + area[3] + 0.5,
                                "{} is reachable outside the rows area: {at}",
                                hit.label
                            );
                        }
                        for (i, r) in built.row_rects.iter().enumerate() {
                            for (j, s) in built.row_rects.iter().enumerate().skip(i + 1) {
                                assert!(!overlaps(*r, *s), "rows {i} and {j} overlap: {at}");
                            }
                        }
                        for (i, (ra, pa, a)) in built.parts.iter().enumerate() {
                            let row = built.row_rects[*ra];
                            assert!(
                                a[0] >= row[0] - 0.5
                                    && a[0] + a[2] <= row[0] + row[2] + 0.5
                                    && a[1] >= row[1] - 0.5
                                    && a[1] + a[3] <= row[1] + row[3] + 0.5,
                                "{pa} of row {ra} leaves its row: {at}"
                            );
                            for (rb, pb, b) in built.parts.iter().skip(i + 1) {
                                assert!(
                                    ra != rb || !overlaps(*a, *b),
                                    "{pa} and {pb} of row {ra} overlap: {at}"
                                );
                            }
                        }
                        if built.visible == 0 || scroll + built.visible >= built.total {
                            break;
                        }
                        scroll += built.visible;
                    }
                }
            }
        }
    }
}
