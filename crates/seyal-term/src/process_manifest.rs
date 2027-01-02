//! The process-icon manifest (`docs/design/design-system.md` §4): which glyph and hue stand for
//! which program. The shipped default is data (`process_icons.txt`); the `ui.process_icons`
//! setting adds entries in the same form and wins over it. Nothing about a tool is in code.

use super::gpu::UiColor;
use std::sync::{Arc, OnceLock, RwLock};

/// The shipped default entries.
const DEFAULT: &str = include_str!("process_icons.txt");
/// The tile colour of a program in no entry.
pub(crate) const NEUTRAL: UiColor = [0x7b, 0x7d, 0x89, 255];
/// What an unknown glyph name draws (and a program with no known name: the neutral tile).
pub(crate) const FALLBACK_GLYPH: &str = "shell";
/// What a program in no entry draws, on a hue taken from its name.
pub(crate) const UNKNOWN_GLYPH: &str = "run";
/// Hues for programs in no entry, picked by a stable hash of the name: mid-weight so the white
/// glyph reads on light and dark surfaces alike, and spread so neighbours differ.
const UNKNOWN_HUES: [UiColor; 8] = [
    [0x6c, 0x7a, 0xe0, 255],
    [0xc0, 0x68, 0x9b, 255],
    [0x3f, 0x9f, 0xa8, 255],
    [0xb9, 0x8a, 0x3e, 255],
    [0x7f, 0x9b, 0x3f, 255],
    [0x9a, 0x6f, 0xd0, 255],
    [0xd0, 0x70, 0x5a, 255],
    [0x4d, 0x8f, 0xd0, 255],
];
/// A tile token that starts with this names a glyph, not a program: the tile of a folder.
pub(crate) const GLYPH_TOKEN: char = ':';
/// How many launchers a command may be wrapped in (`sudo uv run pytest`).
const MAX_LAUNCH_DEPTH: usize = 4;

/// The hue for a program in no entry: FNV-1a of the name picks from `UNKNOWN_HUES`.
pub(crate) fn hashed_hue(program: &str) -> UiColor {
    let hash = program.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    UNKNOWN_HUES[hash as usize % UNKNOWN_HUES.len()]
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub glyph: String,
    pub color: UiColor,
    pub programs: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Manifest {
    entries: Vec<Entry>,
    /// `@kind glyph colour` lines: the tile of a kind that is not a program (first match wins).
    kinds: Vec<(String, Icon)>,
    /// `@marker FILE glyph` lines, in priority order.
    markers: Vec<(String, String)>,
    /// `@launcher NAME [WORD...]` lines: a program and the words that follow it before the
    /// program it runs.
    launchers: Vec<(String, Vec<String>)>,
}

/// The glyph and colour for a program.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Icon {
    pub glyph: String,
    pub color: UiColor,
}

impl Icon {
    /// The same glyph on the neutral tile.
    fn neutral(mut self) -> Self {
        self.color = NEUTRAL;
        self
    }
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
        let lines: Vec<&str> = text
            .split(['\n', ';'])
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect();
        let kinds = lines
            .iter()
            .filter_map(|line| {
                let mut words = line.strip_prefix('@')?.split_whitespace();
                let kind = words.next()?.to_lowercase();
                if matches!(kind.as_str(), "marker" | "launcher") {
                    return None;
                }
                let glyph = words.next()?.to_lowercase();
                let color = hex(words.next()?)?;
                Some((kind, Icon { glyph, color }))
            })
            .collect();
        let markers = lines
            .iter()
            .filter_map(|line| {
                let mut words = line.strip_prefix("@marker")?.split_whitespace();
                let file = words.next()?.to_owned();
                let glyph = words.next()?.to_lowercase();
                Some((file, glyph))
            })
            .collect();
        let launchers = lines
            .iter()
            .filter_map(|line| {
                let mut words = line.strip_prefix("@launcher")?.split_whitespace();
                let name = words.next()?.to_lowercase();
                Some((name, words.map(str::to_lowercase).collect()))
            })
            .collect();
        let entries = lines
            .into_iter()
            .filter(|line| !line.starts_with('@'))
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                let glyph = words.next()?.to_lowercase();
                let color = hex(words.next()?)?;
                // `cargo+test` is the two words `cargo test`: a program and its subcommand.
                let programs: Vec<String> = words
                    .map(|word| word.to_lowercase().replace('+', " "))
                    .collect();
                (!programs.is_empty()).then_some(Entry {
                    glyph,
                    color,
                    programs,
                })
            })
            .collect();
        Self {
            entries,
            kinds,
            markers,
            launchers,
        }
    }

    /// The shipped manifest followed by nothing; user entries are put in front by `with_user`.
    pub(crate) fn shipped() -> Self {
        Self::parse(DEFAULT)
    }

    /// `user` entries first, then the shipped ones.
    pub(crate) fn with_user(user: &str) -> Self {
        let mut manifest = Self::parse(user);
        let shipped = Self::shipped();
        manifest.entries.extend(shipped.entries);
        manifest.kinds.extend(shipped.kinds);
        manifest.markers.extend(shipped.markers);
        manifest.launchers.extend(shipped.launchers);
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

    /// The tile of a glyph by name, in the hue of the first entry that names it.
    pub(crate) fn glyph_icon(&self, glyph: &str) -> Icon {
        let color = self
            .entries
            .iter()
            .find(|entry| entry.glyph == glyph)
            .map_or(NEUTRAL, |entry| entry.color);
        Icon {
            glyph: glyph.to_owned(),
            color,
        }
    }

    /// Whether `program` stands for a shell: the glyph the shipped list gives shells.
    pub(crate) fn is_shell(&self, program: &str) -> bool {
        self.lookup(program)
            .is_some_and(|icon| icon.glyph == FALLBACK_GLYPH)
    }

    /// The `@marker` lines: file name (or `*.ext`) and the glyph it gives.
    pub(crate) fn markers(&self) -> &[(String, String)] {
        &self.markers
    }

    /// The program that `program` (a launcher such as `uv run` or `sudo`) runs, read from its
    /// command-line words `argv` (untrusted; only the resolved name leaves this function). A
    /// program that is not a launcher, or whose `argv` does not start with it, resolves to
    /// itself.
    pub(crate) fn resolve_launcher(&self, program: &str, argv: &[String]) -> String {
        let mut current = program.to_owned();
        if argv
            .first()
            .is_none_or(|first| super::process_tile::program_name(first) != current)
        {
            return current;
        }
        let words: Vec<&str> = argv[1..]
            .iter()
            .map(String::as_str)
            .filter(|word| !skipped(word))
            .collect();
        let mut rest = words.as_slice();
        for _ in 0..MAX_LAUNCH_DEPTH {
            let Some(skip) = self
                .launchers
                .iter()
                .filter(|(name, _)| *name == current)
                .map(|(_, sub)| sub)
                .find(|sub| {
                    rest.len() > sub.len()
                        && sub
                            .iter()
                            .zip(rest)
                            .all(|(want, got)| want.eq_ignore_ascii_case(got))
                })
                .map(Vec::len)
            else {
                break;
            };
            let next = super::process_tile::program_name(rest[skip]);
            if next.is_empty() {
                break;
            }
            rest = &rest[skip + 1..];
            current = next;
        }
        current
    }

    /// `program` (already launcher-resolved) with the subcommand `argv` gives it, when an entry
    /// names that pair (`cargo+test`): "cargo test". Any other program, or one whose first
    /// word after its name is not a listed subcommand, resolves to itself. Options, `VAR=value`
    /// words and a toolchain selector such as `+nightly` are not the subcommand.
    pub(crate) fn resolve_subcommand(&self, program: &str, argv: &[String]) -> String {
        let Some(at) = argv
            .iter()
            .position(|word| super::process_tile::program_name(word) == program)
        else {
            return program.to_owned();
        };
        let next = argv[at + 1..]
            .iter()
            .find(|word| !skipped(word) && !word.starts_with('+'))
            .map(|word| word.to_lowercase());
        if let Some(sub) = next {
            let pair = format!("{program} {sub}");
            if self
                .entries
                .iter()
                .any(|entry| entry.programs.contains(&pair))
            {
                return pair;
            }
        }
        program.to_owned()
    }

    /// The tile of a non-program kind (`notice`, `problem`, `action`, `host`, `file-m`, ...).
    pub(crate) fn kind(&self, name: &str) -> Option<Icon> {
        self.kinds
            .iter()
            .find(|(kind, _)| kind == name)
            .map(|(_, icon)| icon.clone())
    }

    #[cfg(test)]
    pub(crate) fn entries(&self) -> &[Entry] {
        &self.entries
    }
}

/// An option, a `VAR=value` assignment, a bare number or a word that cannot be a program name
/// (such as the `***` that masks a secret) between a launcher and its command.
fn skipped(word: &str) -> bool {
    let plausible = word
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '+' | '-' | '/' | '~' | '@'));
    word.starts_with('-')
        || word.contains('=')
        || !plausible
        || (!word.is_empty() && word.chars().all(|c| c.is_ascii_digit() || c == '.'))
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

/// The installed manifest.
pub(crate) fn installed() -> Arc<Manifest> {
    current().read().map(|m| Arc::clone(&m)).unwrap_or_default()
}

/// The icon for a tile token: a bare program name (its entry; a program in no entry gets the run
/// glyph on a hue from its name; no name the neutral shell tile) or `:glyph`, the tile of a
/// folder.
pub(crate) fn icon_for(program: &str) -> Icon {
    let manifest = installed();
    if let Some(glyph) = program.strip_prefix(GLYPH_TOKEN) {
        return manifest.glyph_icon(glyph);
    }
    if program.is_empty() {
        return manifest.glyph_icon(FALLBACK_GLYPH).neutral();
    }
    manifest.lookup(program).unwrap_or_else(|| Icon {
        glyph: UNKNOWN_GLYPH.to_owned(),
        color: hashed_hue(program),
    })
}

/// The glyph and colour of a non-program kind, from the installed manifest; the neutral tile when
/// no line names it.
pub(crate) fn kind_icon(name: &str) -> Icon {
    let manifest = current().read().map(|m| Arc::clone(&m)).unwrap_or_default();
    manifest.kind(name).unwrap_or(Icon {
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
        assert_eq!(manifest.lookup("cargo").unwrap().glyph, "rust");
        assert_eq!(manifest.lookup("tail").unwrap().glyph, "logs");
        assert_eq!(manifest.lookup("hyperfine").unwrap().glyph, "bench");
        assert_eq!(manifest.lookup("claude").unwrap().glyph, "monogram-cl");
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

    #[test]
    fn kind_lines_set_non_program_tiles_and_users_can_override_them() {
        let shipped = Manifest::shipped();
        assert_eq!(shipped.kind("notice").unwrap().glyph, "bell");
        assert_eq!(shipped.kind("problem").unwrap().glyph, "alert");
        assert_eq!(shipped.kind("action").unwrap().glyph, "command");
        assert_eq!(shipped.kind("host").unwrap().glyph, "remote");
        assert_eq!(shipped.kind("workflow").unwrap().glyph, "run");
        assert_eq!(
            shipped.kind("file-m").unwrap().color,
            [0xd3, 0x9a, 0x2b, 255]
        );
        assert!(shipped.kind("nothing").is_none());
        assert!(
            shipped.lookup("@notice").is_none(),
            "a kind line is not a program entry"
        );
        let user = Manifest::with_user("@notice alert #112233");
        let notice = user.kind("notice").unwrap();
        assert_eq!(
            (notice.glyph.as_str(), notice.color),
            ("alert", [0x11, 0x22, 0x33, 255])
        );
        assert_eq!(user.kind("host").unwrap().glyph, "remote");
    }

    fn argv(words: &str) -> Vec<String> {
        words.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn the_shipped_manifest_covers_the_language_and_tool_kinds() {
        let manifest = Manifest::shipped();
        for (program, glyph) in [
            ("git", "git"),
            ("lazygit", "branch"),
            ("ssh", "ssh"),
            ("sftp", "ssh"),
            ("scp", "ssh"),
            ("mosh", "ssh"),
            ("telnet", "remote"),
            ("node", "node"),
            ("bun", "monogram-bn"),
            ("deno", "monogram-dn"),
            ("rustc", "rust"),
            ("rust-analyzer", "rust"),
            ("python3", "python"),
            ("uv", "python"),
            ("go", "go"),
            ("rails", "ruby"),
            ("gradle", "java"),
            ("k9s", "k8s"),
            ("nvim", "editor"),
            ("psql", "db"),
            ("htop", "monitor"),
            ("terraform", "cloud"),
            ("docker", "container"),
        ] {
            assert_eq!(manifest.lookup(program).unwrap().glyph, glyph, "{program}");
        }
        use crate::app::process_glyph::{GLYPHS, monogram};
        let mut seen = std::collections::HashSet::new();
        for entry in manifest.entries() {
            assert!(
                GLYPHS.contains(&entry.glyph.as_str()) || monogram(&entry.glyph).is_some(),
                "{} has a supported glyph",
                entry.glyph
            );
            for name in &entry.programs {
                assert!(seen.insert(name), "duplicate process icon for {name}");
                let (program, words) = name.split_once(' ').map_or_else(
                    || (name.as_str(), vec![name.clone()]),
                    |(program, _)| (program, argv(name)),
                );
                let token = manifest.resolve_subcommand(program, &words);
                let icon = manifest.lookup(&token).unwrap();
                assert_eq!(
                    (icon.glyph, icon.color),
                    (entry.glyph.clone(), entry.color),
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn marker_and_launcher_lines_parse_and_users_come_first() {
        let shipped = Manifest::shipped();
        assert_eq!(
            shipped.markers()[0],
            ("Cargo.toml".to_owned(), "rust".to_owned())
        );
        assert!(
            shipped
                .markers()
                .iter()
                .any(|(f, g)| f == "*.tf" && g == "cloud")
        );
        assert_eq!(shipped.markers().last().unwrap().0, ".git");
        assert!(shipped.kind("marker").is_none() && shipped.kind("launcher").is_none());
        let user = Manifest::with_user("@marker Makefile build; @launcher doas; @marker broken");
        assert_eq!(
            user.markers()[0],
            ("Makefile".to_owned(), "build".to_owned())
        );
        assert_eq!(
            user.markers()[1].0,
            "Cargo.toml",
            "a marker with no glyph is dropped"
        );
        assert_eq!(user.resolve_launcher("doas", &argv("doas vim x")), "vim");
    }

    #[test]
    fn a_test_runner_subcommand_takes_the_test_tile_and_names_itself() {
        let manifest = Manifest::shipped();
        let resolve =
            |program: &str, words: &str| manifest.resolve_subcommand(program, &argv(words));
        assert_eq!(resolve("cargo", "cargo test -p seyal-core"), "cargo test");
        assert_eq!(resolve("cargo", "cargo +nightly test"), "cargo test");
        assert_eq!(resolve("cargo", "cargo --quiet test"), "cargo test");
        assert_eq!(resolve("cargo", "cargo build --release"), "cargo");
        assert_eq!(resolve("cargo", "cargo"), "cargo");
        assert_eq!(resolve("go", "go test ./..."), "go test");
        assert_eq!(resolve("npm", "npm test"), "npm test");
        assert_eq!(resolve("npm", "npm run build"), "npm");
        for program in [
            "cargo test",
            "go test",
            "npm test",
            "pytest",
            "jest",
            "vitest",
        ] {
            assert_eq!(manifest.lookup(program).unwrap().glyph, "test", "{program}");
        }
        // The lists are data: a user entry adds a runner without code.
        let user = Manifest::with_user("test #2fa36b make+check");
        assert_eq!(
            user.resolve_subcommand("make", &argv("make check")),
            "make check"
        );
        assert_eq!(user.lookup("make check").unwrap().glyph, "test");
        assert_eq!(
            super::super::process_tile::shown_program("/usr/bin/cargo", Some("cargo test")),
            "cargo test"
        );
        assert_eq!(
            super::super::process_tile::shown_program("sudo", Some("vim")),
            "sudo"
        );
    }

    #[test]
    fn launchers_resolve_to_the_program_they_run() {
        let manifest = Manifest::shipped();
        let resolve = |program: &str, words: &str| manifest.resolve_launcher(program, &argv(words));
        assert_eq!(resolve("uv", "uv run pytest -x tests"), "pytest");
        assert_eq!(resolve("uv", "uv run --quiet pytest"), "pytest");
        assert_eq!(resolve("uv", "uv pip install x"), "uv", "pip is not `run`");
        assert_eq!(resolve("uv", "uv run"), "uv", "nothing to run yet");
        assert_eq!(resolve("npx", "npx vitest"), "vitest");
        assert_eq!(resolve("pnpm", "pnpm dlx vitest"), "vitest");
        assert_eq!(resolve("pnpm", "pnpm install"), "pnpm");
        assert_eq!(resolve("bunx", "bunx cowsay hi"), "cowsay");
        assert_eq!(resolve("sudo", "sudo -E /usr/bin/vim /etc/hosts"), "vim");
        assert_eq!(resolve("env", "env FOO=1 BAR=2 cargo build"), "cargo");
        assert_eq!(resolve("watch", "watch -n 2 kubectl get pods"), "kubectl");
        assert_eq!(resolve("poetry", "poetry run pytest"), "pytest");
        assert_eq!(resolve("bundle", "bundle exec rspec"), "rspec");
        assert_eq!(
            resolve("sudo", "sudo uv run pytest"),
            "pytest",
            "launchers nest"
        );
        assert_eq!(
            resolve("sudo", "sudo sudo sudo sudo sudo sudo vim"),
            "sudo",
            "depth is bounded"
        );
        assert_eq!(
            resolve("uv", "uv run --token *** pytest"),
            "pytest",
            "a masked secret is skipped"
        );
        assert_eq!(resolve("zsh", "zsh -l"), "zsh");
        assert_eq!(
            resolve("uv", "something else run pytest"),
            "uv",
            "argv must be the program's"
        );
        assert_eq!(resolve("uv", ""), "uv");
    }

    #[test]
    fn programs_in_no_entry_get_the_run_glyph_on_a_stable_hue_from_a_fixed_palette() {
        assert_eq!(hashed_hue("mytool"), hashed_hue("mytool"));
        assert!(UNKNOWN_HUES.contains(&hashed_hue("mytool")));
        let hues: std::collections::HashSet<_> = [
            "alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta",
        ]
        .iter()
        .map(|name| hashed_hue(name))
        .collect();
        assert!(hues.len() >= 4, "different tools look different");
        // The hash is pinned: a change would recolour every unknown tool.
        assert_eq!(hashed_hue("mytool"), UNKNOWN_HUES[pinned("mytool")]);
        let icon = icon_for("mytool");
        assert_eq!(
            (icon.glyph.as_str(), icon.color),
            (UNKNOWN_GLYPH, hashed_hue("mytool"))
        );
        assert_eq!(icon_for("").glyph, FALLBACK_GLYPH);
        assert_eq!(icon_for("zsh").glyph, "shell");
        assert_eq!(icon_for(":build").glyph, "build");
        assert_eq!(icon_for(":build").color, [0xc9, 0x86, 0x36, 255]);
    }

    fn pinned(name: &str) -> usize {
        // FNV-1a, written out again, so the test fails if the production hash changes.
        let mut hash: u32 = 2_166_136_261;
        for byte in name.bytes() {
            hash ^= u32::from(byte);
            hash = hash.wrapping_mul(16_777_619);
        }
        hash as usize % 8
    }
}
