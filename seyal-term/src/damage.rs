use seyal_protocol::screen::Row;

/// Rows that changed since the last uploaded screen. A dimension change damages every row.
pub(crate) fn changed_rows(previous: &[Row], current: &[Row]) -> Vec<usize> {
    if previous.len() != current.len() {
        return (0..current.len()).collect();
    }
    current
        .iter()
        .enumerate()
        .filter_map(|(i, row)| (previous[i] != *row).then_some(i))
        .collect()
}

/// A row can change position without changing its terminal bytes.
pub(crate) fn with_geometry(
    changed: Vec<usize>,
    cols: usize,
    rows: usize,
    previous_offsets: &[Option<[f32; 2]>],
    offsets: &[Option<[f32; 2]>],
    previous_transforms: &[[f32; 5]],
    transforms: &[[f32; 5]],
) -> Vec<usize> {
    let mut changed = changed.into_iter().peekable();
    (0..rows)
        .filter(|&row| {
            if changed.next_if_eq(&row).is_some() {
                return true;
            }
            let range = (row * cols)..((row + 1) * cols);
            previous_offsets.get(range.clone()) != offsets.get(range.clone())
                || previous_transforms.get(range.clone()) != transforms.get(range)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use seyal_protocol::screen::Cell;

    #[test]
    fn reports_only_rows_with_different_cells() {
        let a = vec![vec![Cell::default()], vec![Cell::default()]];
        let mut b = a.clone();
        b[1][0].text = "x".into();
        assert_eq!(changed_rows(&a, &b), vec![1]);
    }

    #[test]
    fn dimension_change_damages_every_visible_row() {
        assert_eq!(
            changed_rows(
                &[vec![Cell::default()]],
                &[vec![Cell::default()], vec![Cell::default()]]
            ),
            vec![0, 1]
        );
    }
}
