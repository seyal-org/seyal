//! A command as lines a person can read to the end: every line break a real line with a mark,
//! runs of spaces and every character that hides or reorders text made visible, and each line
//! wrapped so nothing is cut. What runs is what these lines show.

/// One line of the card's command box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Line {
    /// The step it belongs to, counting from zero.
    pub step: usize,
    /// The first line of its step: the step's number sits beside it.
    pub first: bool,
    pub text: String,
}

const BREAK: char = '\u{21b5}';
const TAB: char = '\u{2192}';
const SPACE: char = '\u{b7}';

/// Whether `c` is drawn as itself: printable, not a space, not one of the marks above.
fn plain(c: char) -> bool {
    // The marks themselves are named too, so a mark in a command cannot pass for a space run.
    !c.is_control() && !c.is_whitespace() && !format_like(c) && !matches!(c, BREAK | TAB | SPACE)
}

/// Characters that take no room, or change the order or the look of what is around them.
fn format_like(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
        | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// One line of a command with every character visible.
pub(super) fn visible(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == ' ' {
            let run = chars[i..].iter().take_while(|c| **c == ' ').count();
            // A lone space is a space; a run of them is dots, so its length can be counted.
            out.extend(std::iter::repeat_n(if run >= 2 { SPACE } else { ' ' }, run));
            i += run;
            continue;
        }
        if c == '<' && chars[i + 1..].starts_with(&['U', '+']) {
            // What looks like a mark is named, so no text can pass for one.
            out.push_str("<U+003C>");
        } else if c == '\t' {
            out.push(TAB);
        } else if plain(c) {
            out.push(c);
        } else {
            out.push_str(&format!("<U+{:04X}>", c as u32));
        }
        i += 1;
    }
    out
}

/// How many cells of the terminal's face `c` takes: none for a mark that joins the one before,
/// two for anything that may be drawn wide (it is never counted narrower than it is), else one.
pub(super) fn cells(c: char) -> usize {
    match c {
        '\u{300}'..='\u{36f}'
        | '\u{483}'..='\u{489}'
        | '\u{591}'..='\u{5bd}'
        | '\u{1ab0}'..='\u{1aff}'
        | '\u{1dc0}'..='\u{1dff}'
        | '\u{200c}'..='\u{200d}'
        | '\u{20d0}'..='\u{20ff}'
        | '\u{fe00}'..='\u{fe0f}'
        | '\u{fe20}'..='\u{fe2f}' => 0,
        c if c >= '\u{1100}' => 2,
        _ => 1,
    }
}

/// How many cells `text` takes.
pub(super) fn width(text: &str) -> usize {
    text.chars().map(cells).sum()
}

/// `text` cut into pieces of at most `limit` cells, never inside a `<U+XXXX>` mark.
fn wrap(text: &str, limit: usize) -> Vec<String> {
    let limit = limit.max(12);
    let mut out = Vec::new();
    let mut current = String::new();
    let mut used = 0;
    let mut rest = text;
    while !rest.is_empty() {
        let token_len = if rest.starts_with("<U+")
            && let Some(end) = rest.find('>')
            && end <= 10
        {
            end + 1
        } else {
            rest.chars().next().map_or(0, char::len_utf8)
        };
        let token = &rest[..token_len];
        let w = width(token);
        if used + w > limit && used > 0 {
            out.push(std::mem::take(&mut current));
            used = 0;
        }
        current.push_str(token);
        used += w;
        rest = &rest[token_len..];
    }
    if !current.is_empty() || out.is_empty() {
        out.push(current);
    }
    out
}

/// Every line of every command, as it is drawn: at most `cols` cells wide.
pub(super) fn display(commands: &[String], cols: usize) -> Vec<Line> {
    let mut lines = Vec::new();
    for (step, command) in commands.iter().enumerate() {
        let normal = command.replace("\r\n", "\n").replace('\r', "\n");
        let logical: Vec<&str> = normal.split('\n').collect();
        let last = logical.len() - 1;
        let mut first = true;
        for (at, piece) in logical.iter().enumerate() {
            let mut text = visible(piece);
            if at < last {
                text.push(BREAK);
            }
            for part in wrap(&text, cols) {
                lines.push(Line {
                    step,
                    first,
                    text: part,
                });
                first = false;
            }
        }
    }
    lines
}

/// The command a run of lines stands for: every mark taken back to the character it shows.
#[cfg(test)]
pub(super) fn decode(lines: &[Line], step: usize) -> String {
    let text: String = lines
        .iter()
        .filter(|l| l.step == step)
        .map(|l| l.text.as_str())
        .collect();
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("<U+")
            && let Some(end) = rest.find('>')
            && let Ok(code) = u32::from_str_radix(&rest[3..end], 16)
            && let Some(ch) = char::from_u32(code)
        {
            out.push(ch);
            rest = &rest[end + 1..];
            continue;
        }
        out.push(match c {
            '\u{21b5}' => '\n',
            '\u{2192}' => '\t',
            '\u{b7}' => ' ',
            other => other,
        });
        rest = &rest[c.len_utf8()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(lines: &[Line]) -> Vec<&str> {
        lines.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn a_line_break_is_a_real_line_with_a_mark() {
        let lines = display(&["npm test # then\ntouch SECOND".to_owned()], 80);
        assert_eq!(texts(&lines), ["npm test # then\u{21b5}", "touch SECOND"]);
        assert!(lines[0].first && !lines[1].first);
        assert!(lines.iter().all(|l| l.step == 0));
    }

    #[test]
    fn a_long_run_of_spaces_is_counted_and_the_tail_is_reached() {
        let command = format!("npm test{} ; touch TAIL", " ".repeat(200));
        let lines = display(&[command], 60);
        let joined: String = lines.iter().map(|l| l.text.as_str()).collect();
        assert!(joined.contains("touch TAIL"));
        assert_eq!(joined.matches('\u{b7}').count(), 201);
        assert!(lines.len() > 3);
        assert!(lines.iter().all(|l| width(&l.text) <= 60));
    }

    #[test]
    fn characters_that_hide_or_reorder_text_are_named() {
        assert_eq!(visible("a\u{202e}b"), "a<U+202E>b");
        assert_eq!(visible("a\u{200b}b"), "a<U+200B>b");
        assert_eq!(visible("a\u{feff}b"), "a<U+FEFF>b");
        assert_eq!(visible("a\u{7}b"), "a<U+0007>b");
        assert_eq!(visible("a\u{a0}b"), "a<U+00A0>b");
        assert_eq!(visible("a\tb"), "a\u{2192}b");
        assert_eq!(visible("a b"), "a b");
        // A wrapped mark is never cut in two.
        let lines = display(&["aaaaaaa\u{202e}bbbbbbb".to_owned()], 8);
        assert!(
            lines
                .iter()
                .all(|l| !l.text.contains("<U+202") || l.text.contains("<U+202E>"))
        );
    }

    #[test]
    fn every_step_comes_out_and_an_empty_command_is_a_line() {
        let commands: Vec<String> = (0..40).map(|i| format!("echo step{i}")).collect();
        let lines = display(&commands, 80);
        assert_eq!(lines.len(), 40);
        assert_eq!(lines.iter().filter(|l| l.first).count(), 40);
        assert_eq!(display(&[String::new()], 80).len(), 1);
    }

    /// Whatever a command holds, its lines come back as that command, and none is wider than the
    /// box: what is drawn is what runs.
    #[test]
    fn random_commands_come_back_whole_and_fit() {
        let pieces: [&str; 14] = [
            "a",
            "echo ",
            " ",
            "  ",
            "\u{6f22}",
            "\u{1f600}",
            "e\u{301}",
            "\u{202e}",
            "\u{200b}",
            "\n",
            "\t",
            "\u{a0}",
            "\u{1100}",
            "\u{7}",
        ];
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for round in 0..300 {
            let mut command = String::new();
            for _ in 0..(round % 40 + 1) {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                command.push_str(pieces[(seed % pieces.len() as u64) as usize]);
            }
            for cols in [12, 20, 37, 80] {
                let lines = display(std::slice::from_ref(&command), cols);
                assert!(
                    lines.iter().all(|l| width(&l.text) <= cols),
                    "{command:?} at {cols}"
                );
                assert_eq!(decode(&lines, 0), command, "{command:?} at {cols}");
            }
        }
    }
}
