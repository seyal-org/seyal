//! Text measuring and wrapping for the sheet's layout (measured face when known, else an estimate).

/// Width in points of one character, shaped in the face the sheet draws with (a generous
/// estimate where no face is installed, as in headless tests).
pub(super) fn char_width(c: char, size: f32) -> f32 {
    tw(c.encode_utf8(&mut [0; 4]), size)
}

/// Width in points of `s`. Measured in the widest weight the sheet draws, so a box sized from it
/// never cuts text of a lighter weight.
pub(super) fn tw(s: &str, size: f32) -> f32 {
    crate::app::kit::text_width_w(s, size, crate::app::kit::Weight::Semibold)
}

/// Words wrapped to `width` points, at most `max_lines` lines (the last ends in an ellipsis when
/// text was left out). A word wider than a line is split.
pub(super) fn wrap(text: &str, size: f32, width: f32, max_lines: usize) -> Vec<String> {
    let lines = wrap_greedy(text, size, width, max_lines);
    // A last line that is a lone word or two is an orphan: narrow the box, as far as keeps the
    // same number of lines, until the lines are more even.
    let short = |lines: &[String]| {
        lines.last().is_some_and(|l| {
            l.split_whitespace().count() < 3 && tw(l, size) < width * 0.3
                || tw(l, size) < width * 0.2
        })
    };
    if lines.len() < 2
        || lines.len() > max_lines
        || lines.last().is_some_and(|l| l.ends_with('…'))
        || !short(&lines)
    {
        return lines;
    }
    let (mut lo, mut hi) = (width * 0.55, width);
    let mut best = lines;
    for _ in 0..7 {
        let mid = (lo + hi) * 0.5;
        let narrower = wrap_greedy(text, size, mid, max_lines);
        if narrower.len() == best.len() && !narrower.last().is_some_and(|l| l.ends_with('…')) {
            hi = mid;
            best = narrower;
        } else {
            lo = mid;
        }
    }
    best
}

fn wrap_greedy(text: &str, size: f32, width: f32, max_lines: usize) -> Vec<String> {
    let width = width.max(size * 4.0);
    let space = char_width(' ', size);
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut used = 0.0;
    for word in text.split_whitespace() {
        let mut word = word.to_owned();
        loop {
            let w = tw(&word, size);
            let gap = if line.is_empty() { 0.0 } else { space };
            if used + gap + w <= width {
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(&word);
                used += gap + w;
                break;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                used = 0.0;
                continue;
            }
            // Wider than a line by itself: take what fits.
            let mut take = String::new();
            let mut taken = 0.0;
            for c in word.chars() {
                let cw = char_width(c, size);
                if taken + cw > width && !take.is_empty() {
                    break;
                }
                take.push(c);
                taken += cw;
            }
            word = word[take.len()..].to_owned();
            lines.push(take);
            if word.is_empty() {
                break;
            }
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            while !last.is_empty() && tw(last, size) + char_width('…', size) > width {
                last.pop();
            }
            last.push('…');
        }
    }
    lines
}
