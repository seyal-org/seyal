//! Text with VT cell ownership, before it is saved or displayed again.

use crate::{engine::vt::history::Span, redact};

pub(super) type Lines = Vec<Vec<Span>>;

/// Source zero is reserved for display rules, which never enter saved or carried text.
pub(super) const PRESENTATION: u64 = 0;

/// Give unmarked text in an inherited block its best established owner. An exact cell
/// owner stays authoritative even if it lies in a row located by a legacy boundary.
pub(super) fn mark_legacy(
    lines: &mut Lines,
    plain: &[String],
    block: &super::history_blocks::Block,
    screen: &super::history_blocks::Screen,
    source: u64,
) -> bool {
    let Some(range) = block.range(plain, screen) else {
        return false;
    };
    for span in lines[range].iter_mut().flatten() {
        span.source.get_or_insert(source);
    }
    true
}

/// Omit displayed spans for a save, or only the cleared sources for Reconnect. Keep a space
/// between surviving runs if a removed run separated them on the screen.
pub(super) fn keep(lines: Lines, mut remove: impl FnMut(u64) -> bool) -> Lines {
    lines
        .into_iter()
        .filter_map(|line| {
            let mut removed = false;
            let mut any_removed = false;
            let mut kept: Vec<Span> = Vec::new();
            for span in line {
                if span.source.is_some_and(&mut remove) {
                    any_removed = true;
                    removed = !kept.is_empty();
                } else {
                    if removed
                        && let Some(last) = kept.last_mut()
                        && !last.text.ends_with(char::is_whitespace)
                        && !span.text.starts_with(char::is_whitespace)
                    {
                        last.text.push(' ');
                    }
                    removed = false;
                    kept.push(span);
                }
            }
            (!any_removed || kept.iter().any(|span| !span.text.trim().is_empty())).then_some(kept)
        })
        .collect()
}

pub(super) fn text(line: &[Span]) -> String {
    line.iter().map(|span| span.text.as_str()).collect()
}

/// Mask across ownership boundaries, then split for presentation without changing each span's
/// owner. `current` owns every span written by the current session.
pub(super) fn prepare(lines: Lines, current: u64, literals: &[String], max: usize) -> Lines {
    let mut out = Vec::new();
    for line in lines {
        let parts = line
            .into_iter()
            .map(|span| (span.source.unwrap_or(current), span.text))
            .collect();
        let mut row = Vec::new();
        let mut len = 0;
        for (source, text) in redact::scrub_spans(parts, literals) {
            for c in text.chars().filter(|c| !c.is_control()) {
                if len == super::restore::MAX_LINE {
                    out.push(std::mem::take(&mut row));
                    len = 0;
                }
                if let Some(last) = row
                    .last_mut()
                    .filter(|span: &&mut Span| span.source == Some(source))
                {
                    last.text.push(c);
                } else {
                    row.push(Span {
                        source: Some(source),
                        text: c.to_string(),
                    });
                }
                len += 1;
            }
        }
        while let Some(span) = row.last_mut() {
            span.text.truncate(span.text.trim_end().len());
            if !span.text.is_empty() {
                break;
            }
            row.pop();
        }
        out.push(row);
    }
    while out.last().is_some_and(Vec::is_empty) {
        out.pop();
    }
    out.drain(..out.len().saturating_sub(max));
    out
}
