//! Paths as a person reads them: pure string logic for Windows-style and POSIX-style paths, so
//! the same rules run (and are tested) on every platform. Nothing here touches the filesystem and
//! nothing is resolved: `..` and symlinked folders stay as written, because the path a shell
//! reports is the path the person knows it by.
//!
//! Used for the home abbreviation (`~`), the folder a tab or pane is named after, and for the
//! check that a project folder really contains the working directory it is said to.

/// Where a path starts.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Root<'a> {
    /// No root: a relative path.
    None,
    /// `/`.
    Posix,
    /// `C:\` (the letter, upper case).
    Drive(char),
    /// `\\server\share`, also `\\?\UNC\server\share`.
    Unc(&'a str, &'a str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Parsed<'a> {
    root: Root<'a>,
    parts: Vec<&'a str>,
    /// The separator the path is written with.
    sep: char,
}

fn windows_split(rest: &str) -> Vec<&str> {
    rest.split(['\\', '/'])
        .filter(|part| !part.is_empty() && *part != ".")
        .collect()
}

fn parse(path: &str) -> Parsed<'_> {
    let path = path.trim();
    // The verbatim and device prefixes carry the same path as the plain forms.
    let (path, verbatim) = match path
        .strip_prefix("\\\\?\\")
        .or_else(|| path.strip_prefix("\\\\.\\"))
    {
        Some(rest) => (rest, true),
        None => (path, false),
    };
    if verbatim && let Some(rest) = path.strip_prefix("UNC\\") {
        let parts = windows_split(rest);
        if parts.len() >= 2 {
            return Parsed {
                root: Root::Unc(parts[0], parts[1]),
                parts: parts[2..].to_vec(),
                sep: '\\',
            };
        }
    }
    if !verbatim && path.starts_with("\\\\") {
        let parts = windows_split(path);
        if parts.len() >= 2 {
            return Parsed {
                root: Root::Unc(parts[0], parts[1]),
                parts: parts[2..].to_vec(),
                sep: '\\',
            };
        }
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Parsed {
            root: Root::Drive(char::from(bytes[0]).to_ascii_uppercase()),
            parts: windows_split(&path[2..]),
            sep: '\\',
        };
    }
    // A backslash is a separator only in a path that is Windows-style on the whole; in a POSIX
    // path it is an ordinary character of a file name.
    let (root, rest, sep) = if let Some(rest) = path.strip_prefix('/') {
        (Root::Posix, rest, '/')
    } else {
        (Root::None, path, '/')
    };
    Parsed {
        root,
        parts: rest
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .collect(),
        sep,
    }
}

fn same(a: &str, b: &str, fold: bool) -> bool {
    if fold {
        a.chars()
            .flat_map(char::to_lowercase)
            .eq(b.chars().flat_map(char::to_lowercase))
    } else {
        a == b
    }
}

fn same_root(a: &Root<'_>, b: &Root<'_>) -> bool {
    match (a, b) {
        (Root::Unc(s1, h1), Root::Unc(s2, h2)) => same(s1, s2, true) && same(h1, h2, true),
        _ => a == b,
    }
}

/// Whether paths of this style compare without regard to case: Windows-style paths always, and
/// POSIX-style ones on macOS (its default volumes are case-insensitive).
fn folds(parsed: &Parsed<'_>, posix_folds: bool) -> bool {
    !matches!(parsed.root, Root::None | Root::Posix) || posix_folds
}

/// Whether `path` is `root` or lies below it.
pub(crate) fn is_within(root: &str, path: &str) -> bool {
    within(root, path, cfg!(target_os = "macos"))
}

fn within(root: &str, path: &str, posix_folds: bool) -> bool {
    let (root, path) = (parse(root), parse(path));
    if root.root == Root::None || !same_root(&root.root, &path.root) {
        return false;
    }
    let fold = folds(&path, posix_folds);
    root.parts.len() <= path.parts.len()
        && root
            .parts
            .iter()
            .zip(&path.parts)
            .all(|(a, b)| same(a, b, fold))
}

/// The last folder of a path: `None` for a root (`/`, `C:\`, `\\server\share`).
#[cfg(test)]
fn leaf(path: &str) -> Option<&str> {
    parse(path).parts.last().copied()
}

/// A root written out (`/`, `C:\`, `\\server\share`), or `None` for a path that is not one.
fn root_text(parsed: &Parsed<'_>) -> Option<String> {
    match &parsed.root {
        Root::None => None,
        Root::Posix => Some("/".into()),
        Root::Drive(letter) => Some(format!("{letter}:\\")),
        Root::Unc(server, share) => Some(format!("\\\\{server}\\{share}")),
    }
}

/// The name a folder goes by: its last component, `Home` for the home directory, and the root
/// itself for a root.
pub(crate) fn folder_name(path: &str, homes: &[String]) -> String {
    folder_name_with(path, homes, cfg!(target_os = "macos"))
}

fn folder_name_with(path: &str, homes: &[String], posix_folds: bool) -> String {
    let parsed = parse(path);
    if is_home(&parsed, homes, posix_folds) {
        return "Home".into();
    }
    match parsed.parts.last() {
        Some(last) => (*last).to_owned(),
        None => root_text(&parsed).unwrap_or_else(|| path.trim().to_owned()),
    }
}

fn home_parts<'a>(
    parsed: &Parsed<'_>,
    homes: &'a [String],
    posix_folds: bool,
) -> Option<(usize, Parsed<'a>)> {
    let fold = folds(parsed, posix_folds);
    homes.iter().find_map(|home| {
        let home = parse(home);
        let hit = home.root != Root::None
            && same_root(&home.root, &parsed.root)
            && home.parts.len() <= parsed.parts.len()
            && home
                .parts
                .iter()
                .zip(&parsed.parts)
                .all(|(a, b)| same(a, b, fold));
        hit.then_some((home.parts.len(), home))
    })
}

fn is_home(parsed: &Parsed<'_>, homes: &[String], posix_folds: bool) -> bool {
    home_parts(parsed, homes, posix_folds).is_some_and(|(n, _)| n == parsed.parts.len())
        || (parsed.root == Root::None && parsed.parts == ["~"])
}

/// The path as a person writes it: `~` and `~/rest` under any of `homes`, otherwise as given
/// (without a trailing separator). The separator stays the one the path used.
pub(crate) fn tilde(path: &str, homes: &[String]) -> String {
    tilde_with(path, homes, cfg!(target_os = "macos"))
}

fn tilde_with(path: &str, homes: &[String], posix_folds: bool) -> String {
    let parsed = parse(path);
    if let Some((skip, _)) = home_parts(&parsed, homes, posix_folds) {
        let rest = &parsed.parts[skip..];
        return if rest.is_empty() {
            "~".to_owned()
        } else {
            format!("~{}{}", parsed.sep, rest.join(&parsed.sep.to_string()))
        };
    }
    let trimmed = path.trim();
    match root_text(&parsed) {
        Some(root) if parsed.parts.is_empty() => root,
        _ => {
            let cut = trimmed.trim_end_matches(['/', '\\']);
            if cut.is_empty() && !trimmed.is_empty() {
                trimmed[..1].to_owned()
            } else {
                cut.to_owned()
            }
        }
    }
}

/// The home directories of this account as they may be written: the environment's, the
/// account database's (the environment can name another one, as a second instance run under a
/// private home does) and each one's resolved form. Read once.
pub(crate) fn homes() -> &'static [String] {
    use std::sync::OnceLock;
    static HOMES: OnceLock<Vec<String>> = OnceLock::new();
    HOMES.get_or_init(|| {
        let mut found: Vec<std::path::PathBuf> = Vec::new();
        if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
            found.push(home.into());
        }
        #[cfg(unix)]
        if let Ok(Some(user)) = nix::unistd::User::from_uid(nix::unistd::Uid::current()) {
            found.push(user.dir);
        }
        #[allow(deprecated)]
        if let Some(home) = std::env::home_dir() {
            found.push(home);
        }
        let mut out: Vec<String> = Vec::new();
        for home in found {
            let resolved = home.canonicalize().ok();
            for path in std::iter::once(home).chain(resolved) {
                let text = path.to_string_lossy().into_owned();
                if !text.is_empty() && !out.contains(&text) {
                    out.push(text);
                }
            }
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn homes(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn posix_paths_split_on_slashes_only_and_never_resolve() {
        let p = parse("/home/ana/code/../x\\y/");
        assert_eq!(p.root, Root::Posix);
        assert_eq!(p.parts, ["home", "ana", "code", "..", "x\\y"]);
        assert_eq!(leaf("/home/ana/code/"), Some("code"));
        assert_eq!(leaf("/"), None);
    }

    #[test]
    fn windows_paths_take_either_separator_and_a_drive_letter_in_any_case() {
        let p = parse("c:/Users\\Ana/proj");
        assert_eq!(p.root, Root::Drive('C'));
        assert_eq!(p.parts, ["Users", "Ana", "proj"]);
        assert_eq!(leaf("C:\\Users\\Ana\\proj\\docs\\"), Some("docs"));
        assert_eq!(leaf("C:\\"), None);
    }

    #[test]
    fn verbatim_and_unc_prefixes_read_as_the_plain_path() {
        assert_eq!(parse("\\\\?\\C:\\Users\\Ana").root, Root::Drive('C'));
        assert_eq!(parse("\\\\?\\C:\\Users\\Ana").parts, ["Users", "Ana"]);
        let unc = parse("\\\\fileserver\\home\\ana\\proj");
        assert_eq!(unc.root, Root::Unc("fileserver", "home"));
        assert_eq!(unc.parts, ["ana", "proj"]);
        let verbatim = parse("\\\\?\\UNC\\fileserver\\home\\ana");
        assert_eq!(verbatim.root, Root::Unc("fileserver", "home"));
        assert_eq!(verbatim.parts, ["ana"]);
        assert!(within(
            "\\\\FILESERVER\\Home\\ana",
            "\\\\fileserver\\home\\ana\\proj",
            false
        ));
        assert!(within(
            "C:\\Users\\Ana",
            "\\\\?\\c:\\users\\ana\\proj",
            false
        ));
    }

    #[test]
    fn containment_is_by_whole_components_and_folds_case_where_the_system_does() {
        assert!(within("/work/api", "/work/api", false));
        assert!(within("/work/api", "/work/api/src/lib", false));
        assert!(!within("/work/api", "/work/api-old/src", false));
        assert!(!within("/work/api", "/work", false));
        // Linux: case matters. macOS: it does not. Windows: it never does.
        assert!(!within("/work/Api", "/work/api/src", false));
        assert!(within("/work/Api", "/work/api/src", true));
        assert!(within("D:\\Work\\Api", "d:\\work\\api\\SRC", false));
        assert!(!within("D:\\Work", "E:\\Work\\x", false));
        // A relative path is never a project.
        assert!(!within("work", "work/x", false));
    }

    #[test]
    fn the_home_directory_becomes_a_tilde_in_every_spelling() {
        let linux = homes(&["/home/ana"]);
        assert_eq!(tilde_with("/home/ana", &linux, false), "~");
        assert_eq!(tilde_with("/home/ana/", &linux, false), "~");
        assert_eq!(
            tilde_with("/home/ana/code/system-setup", &linux, false),
            "~/code/system-setup"
        );
        assert_eq!(tilde_with("/home/anna/x", &linux, false), "/home/anna/x");
        assert_eq!(tilde_with("/home/ANA/x", &linux, false), "/home/ANA/x");
        let mac = homes(&["/Users/ana"]);
        assert_eq!(tilde_with("/users/ANA/Dev", &mac, true), "~/Dev");
        // The environment's home and the account's both count.
        let both = homes(&["/private/home", "/Users/ana"]);
        assert_eq!(tilde_with("/Users/ana/Dev/x", &both, false), "~/Dev/x");
        let win = homes(&["C:\\Users\\Ana"]);
        assert_eq!(tilde_with("c:\\users\\ana\\proj", &win, false), "~\\proj");
        assert_eq!(
            tilde_with("\\\\?\\C:\\Users\\Ana\\proj\\docs", &win, false),
            "~\\proj\\docs"
        );
        assert_eq!(tilde_with("C:\\Users\\Ana", &win, false), "~");
        assert_eq!(tilde_with("C:\\Other\\x\\", &win, false), "C:\\Other\\x");
        let unc = homes(&["\\\\fileserver\\home\\ana"]);
        assert_eq!(
            tilde_with("\\\\fileserver\\home\\ana\\x", &unc, false),
            "~\\x"
        );
    }

    #[test]
    fn roots_stay_roots() {
        assert_eq!(tilde_with("/", &[], false), "/");
        assert_eq!(tilde_with("C:\\", &[], false), "C:\\");
        assert_eq!(tilde_with("c:", &[], false), "C:\\");
        assert_eq!(folder_name_with("/", &[], false), "/");
        assert_eq!(folder_name_with("D:\\", &[], false), "D:\\");
        assert_eq!(
            folder_name_with("\\\\srv\\share", &[], false),
            "\\\\srv\\share"
        );
    }

    #[test]
    fn a_folder_goes_by_its_last_name_and_the_home_folder_by_home() {
        let linux = homes(&["/home/ana"]);
        assert_eq!(
            folder_name_with("/home/ana/code/docs/", &linux, false),
            "docs"
        );
        assert_eq!(folder_name_with("/home/ana", &linux, false), "Home");
        assert_eq!(folder_name_with("~", &linux, false), "Home");
        let win = homes(&["C:\\Users\\Ana"]);
        assert_eq!(
            folder_name_with("C:\\Users\\Ana\\proj", &win, false),
            "proj"
        );
        assert_eq!(folder_name_with("c:\\users\\ana", &win, false), "Home");
    }
}
