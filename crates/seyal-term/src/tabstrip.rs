//! Tab strip helpers: tab labels, shared directories and fixed strip dimensions.

use serde_json::Value;

pub(crate) const TAB_GAP: f32 = 2.0;
pub(crate) const TAB_MIN_WIDTH: f32 = 92.0;
pub(crate) const TAB_MAX_WIDTH: f32 = 144.0;
pub(crate) const CLOSE_SIZE: f32 = 18.0;

pub(super) fn is_generic(name: &str) -> bool {
    let name = name.trim();
    matches!(name, "" | "~")
        || name.eq_ignore_ascii_case("tab")
        || name.eq_ignore_ascii_case("terminal")
        || name.eq_ignore_ascii_case("shell")
}

pub(super) fn home_relative_path(path: &str) -> Option<&std::path::Path> {
    use std::{
        path::{Path, PathBuf},
        sync::OnceLock,
    };
    static HOME_PATHS: OnceLock<Option<(PathBuf, Option<PathBuf>)>> = OnceLock::new();
    let home = HOME_PATHS.get_or_init(|| {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        if home.as_os_str().is_empty() {
            return None;
        }
        let resolved = home.canonicalize().ok();
        Some((home, resolved))
    });
    let path = Path::new(path);
    let (configured, resolved) = home.as_ref()?;
    path.strip_prefix(configured)
        .ok()
        .or_else(|| path.strip_prefix(resolved.as_deref()?).ok())
}

pub(super) fn is_home_path(path: &str) -> bool {
    path.trim_end_matches('/') == "~"
        || home_relative_path(path).is_some_and(|relative| relative.as_os_str().is_empty())
}

/// The last path component, or `Home` / `/` for a home or root directory.
pub(super) fn cwd_name(cwd: &str) -> String {
    let trimmed = cwd.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".into();
    }
    if is_home_path(cwd) {
        return "Home".into();
    }
    trimmed.rsplit('/').next().unwrap_or(trimmed).to_owned()
}

pub(super) fn collect(node: &Value, out: &mut Vec<String>) {
    if let Some(pane) = node["pane"].as_str() {
        out.push(pane.to_owned());
    } else if node["type"] == "split" {
        collect(&node["a"], out);
        collect(&node["b"], out);
    }
}

/// Automatic names follow workspace order. Explicit names stay with the tab when it moves.
pub(crate) fn tab_title(tab: &Value, index: usize) -> String {
    tab["name"]
        .as_str()
        .filter(|name| tab["name_is_custom"] == true || !is_generic(name))
        .map_or_else(|| format!("Terminal {}", index + 1), str::to_owned)
}

/// A tab directory is useful only when every pane is known to share it.
pub(super) fn shared_directory<'a>(
    node: &Value,
    cwd: &impl Fn(&str) -> Option<&'a str>,
) -> Option<&'a str> {
    if let Some(pane) = node["pane"].as_str() {
        return cwd(pane).filter(|path| !path.is_empty());
    }
    if node["type"] != "split" {
        return None;
    }
    let left = shared_directory(&node["a"], cwd)?;
    let right = shared_directory(&node["b"], cwd)?;
    (left == right).then_some(left)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbered_tabs_keep_explicit_names_even_when_they_look_generic() {
        assert_eq!(tab_title(&json!({"name":"~"}), 0), "Terminal 1");
        assert_eq!(tab_title(&json!({"name":"tab"}), 1), "Terminal 2");
        assert_eq!(tab_title(&json!({"name":"Terminal"}), 2), "Terminal 3");
        assert_eq!(tab_title(&json!({"name":"Build"}), 3), "Build");
        assert_eq!(
            tab_title(&json!({"name":"Shell","name_is_custom":true}), 1),
            "Shell"
        );
    }

    #[test]
    fn a_tab_only_shows_a_directory_shared_by_all_panes() {
        let split = json!({"type":"split","a":{"pane":"p1"},"b":{"pane":"p2"}});
        assert_eq!(shared_directory(&split, &|_| Some("/work")), Some("/work"));
        assert_eq!(
            shared_directory(&split, &|id| Some(if id == "p1" {
                "/work"
            } else {
                "/src"
            })),
            None
        );
        assert_eq!(
            shared_directory(&split, &|id| (id == "p1").then_some("/work")),
            None
        );
    }
}
