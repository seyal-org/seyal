//! The process-icon manifest (`docs/design/design-system.md` §4): which glyph and hue stand for
//! which program. The shipped default is data (`process_icons.txt`); the `ui.process_icons`
//! setting adds entries in the same form and wins over it. Nothing about a tool is in code.

use super::gpu::UiColor;
use std::sync::{Arc, OnceLock, RwLock};

/// The shipped default entries.
const DEFAULT: &str = include_str!("process_icons.txt");
/// The tile colour of a program in no entry.
pub(crate) const NEUTRAL: UiColor = [0x7b, 0x7d, 0x89, 255];
/// What an unknown program or an unknown glyph name draws.
pub(crate) const FALLBACK_GLYPH: &str = "shell";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub glyph: String,
    pub color: UiColor,
    pub programs: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Manifest {
    entries: Vec<Entry>,
}

/// The glyph and colour for a program.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Icon {
    pub glyph: String,
    pub color: UiColor,
}

fn hex(text: &str) -> Option<UiColor> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.is_ascii() {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?, 255])
}

impl Manifest {
    /// Entries from lines (or `;`-separated entries). Lines starting with `#` are comments; a
    /// malformed entry is skipped so one typo never loses the rest.
    pub(crate) fn parse(text: &str) -> Self {
        let entries = text
            .split(['\n', ';'])
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                let glyph = words.next()?.to_lowercase();
                let color = hex(words.next()?)?;
                let programs: Vec<String> = words.map(str::to_lowercase).collect();
                (!programs.is_empty()).then_some(Entry {
                    glyph,
                    color,
                    programs,
                })
            })
            .collect();
        Self { entries }
    }

    /// The shipped manifest followed by nothing; user entries are put in front by `with_user`.
    pub(crate) fn shipped() -> Self {
        Self::parse(DEFAULT)
    }

    /// `user` entries first, then the shipped ones.
    pub(crate) fn with_user(user: &str) -> Self {
        let mut manifest = Self::parse(user);
        manifest.entries.extend(Self::shipped().entries);
        manifest
    }

    /// The first entry naming `program` (already a bare lower-case name).
    pub(crate) fn lookup(&self, program: &str) -> Option<Icon> {
        self.entries
            .iter()
            .find(|entry| entry.programs.iter().any(|p| p == program))
            .map(|entry| Icon {
                glyph: entry.glyph.clone(),
                color: entry.color,
            })
    }

    #[cfg(test)]
    pub(crate) fn entries(&self) -> &[Entry] {
        &self.entries
    }
}

fn current() -> &'static RwLock<Arc<Manifest>> {
    static CURRENT: OnceLock<RwLock<Arc<Manifest>>> = OnceLock::new();
    CURRENT.get_or_init(|| RwLock::new(Arc::new(Manifest::shipped())))
}

/// Installs the user's `ui.process_icons` entries over the shipped manifest.
pub(crate) fn install(user: &str) {
    let manifest = Arc::new(Manifest::with_user(user));
    if let Ok(mut slot) = current().write() {
        *slot = manifest;
    }
}

/// The icon for a bare program name: its entry, else the neutral shell tile.
pub(crate) fn icon_for(program: &str) -> Icon {
    let manifest = current().read().map(|m| Arc::clone(&m)).unwrap_or_default();
    manifest.lookup(program).unwrap_or(Icon {
        glyph: FALLBACK_GLYPH.to_owned(),
        color: NEUTRAL,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_manifest_parses_and_covers_shells_and_tools() {
        let manifest = Manifest::shipped();
        for program in ["bash", "zsh", "fish", "sh"] {
            assert_eq!(
                manifest.lookup(program).unwrap().glyph,
                "shell",
                "{program}"
            );
        }
        assert_eq!(manifest.lookup("git").unwrap().glyph, "git");
        assert_eq!(manifest.lookup("ls").unwrap().glyph, "folder");
        assert_eq!(manifest.lookup("cargo").unwrap().glyph, "build");
        assert_eq!(manifest.lookup("tail").unwrap().glyph, "logs");
        assert_eq!(manifest.lookup("hyperfine").unwrap().glyph, "bench");
        assert_eq!(manifest.lookup("claude").unwrap().glyph, "agent");
        assert!(manifest.lookup("no-such-tool").is_none());
    }

    #[test]
    fn user_entries_come_first_and_malformed_ones_are_skipped() {
        let manifest =
            Manifest::with_user("test #112233 git ; broken ; build nothex x ; logs #445566 mylog");
        let git = manifest.lookup("git").unwrap();
        assert_eq!(
            (git.glyph.as_str(), git.color),
            ("test", [0x11, 0x22, 0x33, 255])
        );
        assert!(
            manifest.lookup("x").is_none(),
            "an entry with a bad colour is dropped"
        );
        assert_eq!(
            manifest.entries()[1].glyph,
            "logs",
            "broken entries in between are dropped"
        );
        assert_eq!(manifest.lookup("bash").unwrap().glyph, "shell");
    }
}
