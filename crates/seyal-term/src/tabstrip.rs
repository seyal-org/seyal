//! Tab strip helpers: the single-line title a tab shows and the strip's fixed dimensions.

use serde_json::Value;

pub(crate) const TAB_GAP: f32 = 2.0;
pub(crate) const TAB_MIN_WIDTH: f32 = 96.0;
pub(crate) const TAB_MAX_WIDTH: f32 = 168.0;
pub(crate) const CLOSE_SIZE: f32 = 18.0;

pub(super) fn is_generic(name: &str) -> bool {
    let name = name.trim();
    name.is_empty() || name.eq_ignore_ascii_case("terminal") || name.eq_ignore_ascii_case("shell")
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

/// The last path component, or `~` / `/` for a home or root directory.
pub(super) fn cwd_name(cwd: &str) -> String {
    let trimmed = cwd.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".into();
    }
    if is_home_path(cwd) {
        return "~".into();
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

/// A tab's title: the name the user gave it, else what its focused pane is running, else the
/// pane's working directory. Never a generic placeholder when something better is known.
pub(crate) fn tab_title(tab: &Value, panes: &[Value], focused: Option<&str>) -> String {
    if let Some(name) = tab["name"]
        .as_str()
        .filter(|n| tab["name_is_custom"] == true || !is_generic(n))
    {
        return name.to_owned();
    }
    let mut ids = Vec::new();
    collect(&tab["root"], &mut ids);
    let id = focused
        .filter(|f| ids.iter().any(|i| i == f))
        .or_else(|| ids.first().map(String::as_str));
    let pane = id.and_then(|id| panes.iter().find(|p| p["id"] == id));
    if let Some(pane) = pane {
        if let Some(title) = pane["title_override"]
            .as_str()
            .filter(|t| !is_generic(t))
            .or_else(|| pane["title"].as_str().filter(|t| !is_generic(t)))
        {
            return title.to_owned();
        }
        if let Some(cwd) = pane["cwd"].as_str().filter(|c| !c.is_empty()) {
            return cwd_name(cwd);
        }
    }
    "Terminal".into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tab(name: &str) -> Value {
        json!({"id":"t1","name":name,"root":{"pane":"p1"}})
    }

    #[test]
    fn a_renamed_tab_keeps_its_name() {
        assert_eq!(tab_title(&tab("build"), &[], None), "build");
        let mut renamed = tab("Shell");
        renamed["name_is_custom"] = json!(true);
        let pane = json!({"id":"p1","title":"vim","cwd":"/dev"});
        assert_eq!(tab_title(&renamed, &[pane], None), "Shell");
    }

    #[test]
    fn a_generic_tab_shows_the_running_process_then_the_cwd() {
        let process = [json!({"id":"p1","title":"vim","cwd":"/a/b"})];
        assert_eq!(tab_title(&tab("Terminal"), &process, None), "vim");
        let idle = [json!({"id":"p1","title":"terminal","cwd":"/Users/x/proj/"})];
        assert_eq!(tab_title(&tab("Terminal"), &idle, None), "proj");
        let root = [json!({"id":"p1","title":"","cwd":"/"})];
        assert_eq!(tab_title(&tab("Terminal"), &root, None), "/");
    }

    #[test]
    fn the_title_never_names_the_host() {
        assert!(!tab_title(&tab("Terminal"), &[], None).contains("This Mac"));
    }

    #[test]
    fn the_focused_pane_wins_in_a_split_tab() {
        let split = json!({"id":"t1","name":"Terminal","root":{"type":"split","a":{"pane":"p1"},"b":{"pane":"p2"}}});
        let panes = [
            json!({"id":"p1","title":"one"}),
            json!({"id":"p2","title":"two"}),
        ];
        assert_eq!(tab_title(&split, &panes, Some("p2")), "two");
        assert_eq!(tab_title(&split, &panes, Some("elsewhere")), "one");
    }
}
