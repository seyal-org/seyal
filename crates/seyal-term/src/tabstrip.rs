//! Tab strip labels and fixed strip dimensions.

use serde_json::Value;

pub(crate) const TAB_GAP: f32 = 2.0;
pub(crate) const TAB_MIN_WIDTH: f32 = 72.0;
pub(crate) const TAB_MAX_WIDTH: f32 = 200.0;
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

/// The path as a person writes it: `~` and `~/rel` under the home directory, otherwise as given.
pub(super) fn tilde_path(path: &str) -> String {
    match home_relative_path(path) {
        Some(relative) if relative.as_os_str().is_empty() => "~".to_owned(),
        Some(relative) => format!("~/{}", relative.display()),
        None => match path.trim_end_matches('/') {
            "" => "/".to_owned(),
            trimmed => trimmed.to_owned(),
        },
    }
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
#[cfg(test)]
pub(crate) fn tab_title(tab: &Value, index: usize) -> String {
    tab_title_in(tab, index, None)
}

/// The title with the focused pane's folder known. A tab nobody renamed (Core leaves out
/// `name_is_custom` then) shows that folder's name; a renamed tab keeps its name; with no
/// folder known the automatic name is `Terminal N`.
pub(crate) fn tab_title_in(tab: &Value, index: usize, directory: Option<&str>) -> String {
    let named = tab["name"]
        .as_str()
        .filter(|name| tab["name_is_custom"] == true || !is_generic(name));
    let auto = tab["name_is_custom"] != true;
    let folder = directory.filter(|d| auto && !d.trim().is_empty());
    match (folder, named) {
        (Some(path), _) => crate::app::text_safe::clean(&cwd_name(path)),
        (None, Some(name)) => crate::app::text_safe::clean(name),
        (None, None) => format!("Terminal {}", index + 1),
    }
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
    fn an_unrenamed_tab_shows_its_folder_and_a_renamed_one_keeps_its_name() {
        let auto = json!({"name":"~","name_is_custom":false});
        assert_eq!(tab_title_in(&auto, 0, Some("/work/api/")), "api");
        assert_eq!(tab_title_in(&auto, 0, None), "Terminal 1");
        let named = json!({"name":"Build","name_is_custom":true});
        assert_eq!(tab_title_in(&named, 0, Some("/work/api")), "Build");
        // Without a folder an unrenamed tab keeps the name it has.
        assert_eq!(tab_title_in(&json!({"name":"Build"}), 0, None), "Build");
    }
}
