//! The risky paste prompt: what the person is about to paste, summarised so it can be checked.
//! Text with several lines or control characters can run commands as soon as it arrives, so it
//! waits for an answer instead of fading like a toast. No plain-text paste exists in Seyal, so
//! the choices are Paste and Cancel, with Cancel first in focus.

use super::request_layout::{Laid, Simple, Target, lay_out_simple};

/// Lines of the text shown before "N more lines".
const PREVIEW_LINES: usize = 5;
/// Characters of one preview line before it is marked cut.
const PREVIEW_COLS: usize = 56;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Summary {
    pub lines: usize,
    pub bytes: usize,
    /// Escaped ASCII, numbered; a cut line ends in `...`.
    pub preview: Vec<String>,
    pub reasons: Vec<String>,
    pub pane: String,
    /// The pane's environment label when it is a protected target (CONN-004): several lines
    /// always ask there, whatever the paste warning says.
    pub protected: Option<String>,
    /// Files about to go to a saved host (CONN-013): the card then asks about an upload.
    pub upload: Option<Upload>,
}

/// What an upload card names: the host, the folder on it, and the file names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Upload {
    pub host: String,
    pub dir: String,
    pub files: Vec<String>,
}

fn escaped(line: &str) -> String {
    line.chars()
        .map(|c| super::approval::escape(c).unwrap_or_else(|| c.to_string()))
        .collect()
}

pub(super) fn summarize(text: &str, reasons: &[String], pane: &str) -> Summary {
    let all: Vec<&str> = text.lines().collect();
    let mut preview: Vec<String> = all
        .iter()
        .take(PREVIEW_LINES)
        .enumerate()
        .map(|(i, line)| {
            let e = escaped(line);
            let cut = e.chars().count() > PREVIEW_COLS;
            let shown: String = e.chars().take(PREVIEW_COLS).collect();
            format!("{}  {shown}{}", i + 1, if cut { " ..." } else { "" })
        })
        .collect();
    if all.len() > PREVIEW_LINES {
        preview.push(format!("... {} more lines", all.len() - PREVIEW_LINES));
    }
    Summary {
        lines: all.len().max(1),
        bytes: text.len(),
        preview,
        reasons: reasons
            .iter()
            .filter(|r| r.as_str() != "protected")
            .map(|r| escaped(r))
            .collect(),
        pane: escaped(pane),
        protected: None,
        upload: None,
    }
}

pub(super) fn title(s: &Summary) -> String {
    if let Some(u) = &s.upload {
        return match u.files.len() {
            1 => format!("Upload 1 file to \"{}\"?", u.host),
            n => format!("Upload {n} files to \"{}\"?", u.host),
        };
    }
    let n = if s.lines == 1 {
        "1 line".to_owned()
    } else {
        format!("{} lines", s.lines)
    };
    if s.pane == "this terminal" {
        format!("Paste {n} into this terminal?")
    } else {
        format!("Paste {n} into \"{}\"?", s.pane)
    }
}

/// The upload card: nothing is sent before the person says so.
fn lay_out_upload(s: &Summary, u: &Upload, focus: Target, window: (f32, f32)) -> Laid {
    let mut preview: Vec<String> = u
        .files
        .iter()
        .take(PREVIEW_LINES)
        .map(|f| {
            let line = escaped(&format!("{}/{f}", u.dir.trim_end_matches('/')));
            if line.chars().count() > PREVIEW_COLS {
                let tail: String = line
                    .chars()
                    .skip(line.chars().count() - PREVIEW_COLS)
                    .collect();
                format!("...{tail}")
            } else {
                line
            }
        })
        .collect();
    if u.files.len() > PREVIEW_LINES {
        preview.push(format!("... {} more files", u.files.len() - PREVIEW_LINES));
    }
    let paragraphs = vec![
        format!(
            "Each file is copied to the folder shown on {} and its checksum is checked. A file that is already there is never replaced.",
            u.host
        ),
        "The copy uses this host's own connection, so a host that asks you to sign in again, for example with a second factor, asks again.".to_owned(),
    ];
    let go = if u.files.len() == 1 {
        "Upload".to_owned()
    } else {
        format!("Upload {} files", u.files.len())
    };
    lay_out_simple(&Simple {
        kicker: "Upload to a saved host",
        title: &title(s),
        paragraphs: &paragraphs,
        preview: &preview,
        hint: "Y uploads. N or Esc cancels.",
        buttons: &[
            ("Cancel".into(), Target::NotNow, false),
            (go, Target::Send, true),
        ],
        focus,
        window,
    })
}

pub(super) fn lay_out(s: &Summary, focus: Target, window: (f32, f32)) -> Laid {
    if let Some(u) = &s.upload {
        return lay_out_upload(s, u, focus, window);
    }
    let mut paragraphs = vec![
        "Text with several lines or control characters can run commands as soon as it arrives. Check it first."
            .to_owned(),
    ];
    if let Some(label) = &s.protected {
        paragraphs.insert(
            0,
            format!("This pane is labelled {label}, a protected target. Every paste of several lines here is checked first."),
        );
    }
    if !s.reasons.is_empty() {
        paragraphs.push(format!("Why Seyal asks: {}.", s.reasons.join(", ")));
    }
    let paste = if s.lines == 1 {
        "Paste".to_owned()
    } else {
        format!("Paste {} lines", s.lines)
    };
    lay_out_simple(&Simple {
        kicker: if s.protected.is_some() {
            "Protected target"
        } else {
            "Paste needs a check"
        },
        title: &title(s),
        paragraphs: &paragraphs,
        preview: &s.preview,
        hint: "Y pastes. N or Esc cancels.",
        buttons: &[
            ("Cancel".into(), Target::NotNow, false),
            (paste, Target::Send, true),
        ],
        focus,
        window,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_protected_pane_is_named_and_its_reason_is_said_in_words() {
        let mut s = summarize("a\nb", &["protected".into(), "multiline".into()], "db");
        assert_eq!(
            s.reasons,
            ["multiline"],
            "the code is not repeated as a reason"
        );
        s.protected = Some("prod".into());
        let laid = lay_out(&s, Target::NotNow, (900.0, 700.0))
            .items
            .iter()
            .filter_map(|item| match item {
                crate::app::request_layout::Item::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert!(laid.contains("Protected target"), "{laid}");
        assert!(laid.contains("labelled prod, a protected target"), "{laid}");
    }

    #[test]
    fn a_preview_is_escaped_numbered_and_bounded() {
        let text = "cd work\nls \u{1b}[31m\n3\n4\n5\n6\n7";
        let s = summarize(text, &["multiple lines".into()], "api");
        assert_eq!(s.lines, 7);
        assert_eq!(s.preview.len(), PREVIEW_LINES + 1);
        assert_eq!(s.preview[0], "1  cd work");
        assert!(s.preview[1].contains("<U+001B>") && s.preview.iter().all(|l| l.is_ascii()));
        assert_eq!(s.preview[5], "... 2 more lines");
        let long = summarize(&"x".repeat(500), &[], "p");
        assert!(long.preview[0].ends_with("..."));
        assert!(title(&s).contains("7 lines") && title(&s).contains("\"api\""));
    }

    #[test]
    fn cancel_is_the_default_focus_and_both_buttons_can_be_clicked() {
        let s = summarize("a\nb", &[], "api");
        let laid = lay_out(&s, Target::NotNow, (1000.0, 700.0));
        assert!(laid.reviewable);
        for target in [Target::NotNow, Target::Send] {
            let hit = laid
                .hits
                .iter()
                .find(|h| h.target == target)
                .expect("button");
            let p = [hit.rect[0] + 3.0, hit.rect[1] + 3.0];
            assert_eq!(super::super::request_layout::hit_at(&laid, p), Some(target));
        }
    }
}
