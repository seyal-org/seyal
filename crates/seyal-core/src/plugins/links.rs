//! Link handlers: a plugin maps a URL pattern to a typed action. A handler is data. Core never
//! runs plugin code to resolve a link: `plugin.resolve_link` matches the URL against the handlers
//! of active (approved) plugins and returns the action and parameters, and the caller then calls
//! that action under its own scope. A handler naming an action the caller may not call is listed
//! as refused, never run with more authority than the caller has.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    access,
    runtime::{CallResult, Runtime, err},
    sync::LockExt,
};

/// Most handlers one plugin may declare.
pub const MAX_HANDLERS: usize = 16;
const MAX_PATTERN: usize = 256;
const MAX_URL: usize = 2048;
const MAX_PARAMS: usize = 16;
const MAX_PARAM_TEXT: usize = 512;
const MAX_REPLY: usize = 32 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LinkHandler {
    /// A URL pattern: a literal scheme, then text where `*` matches any run of characters.
    pub pattern: String,
    /// The typed action to call, by its registry name.
    pub action: String,
    /// Parameters for it (an object of strings); `{url}` in a value is replaced by the link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Map<String, Value>>,
}

/// Whether `text` matches `pattern`, where `*` matches any run of characters (none included).
pub(crate) fn glob(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    let (first, rest) = (parts[0], &parts[1..]);
    let Some(mut at) = text.strip_prefix(first) else {
        return false;
    };
    let Some((last, middle)) = rest.split_last() else {
        return at.is_empty();
    };
    for m in middle {
        match at.find(m) {
            Some(i) => at = &at[i + m.len()..],
            None => return false,
        }
    }
    at.ends_with(last) && at.len() >= last.len()
}

pub(crate) fn validate(hs: &[LinkHandler]) -> Result<(), &'static str> {
    if hs.len() > MAX_HANDLERS {
        return Err("at most 16 link handlers");
    }
    let plain = |s: &str, max: usize| {
        s.chars().count() <= max
            && !s
                .chars()
                .any(|c| c.is_control() || crate::runtime::scripting::is_invisible(c))
    };
    for h in hs {
        let scheme = h.pattern.split_once(':').map(|(s, _)| s);
        let scheme_ok = scheme.is_some_and(|s| {
            s.chars().next().is_some_and(|c| c.is_ascii_lowercase())
                && s.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "+.-".contains(c))
        });
        if !scheme_ok || h.pattern.len() > MAX_PATTERN || !plain(&h.pattern, MAX_PATTERN) {
            return Err(
                "each link handler pattern needs a literal lowercase scheme (like https:) and at most 256 plain characters",
            );
        }
        let name_ok = !h.action.is_empty()
            && h.action.len() <= 96
            && h.action
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.');
        if !name_ok {
            return Err("each link handler needs an action name like pane.split");
        }
        if let Some(p) = &h.params {
            let ok = p.len() <= MAX_PARAMS
                && p.values()
                    .all(|v| v.as_str().is_some_and(|s| plain(s, MAX_PARAM_TEXT)));
            if !ok {
                return Err(
                    "link handler params: at most 16 plain string values of 512 characters",
                );
            }
        }
    }
    Ok(())
}

/// The parameters of `h` for `url`, with `{url}` filled in.
fn params_for(h: &LinkHandler, url: &str) -> Value {
    let mut out = Map::new();
    for (k, v) in h.params.iter().flatten() {
        out.insert(
            k.clone(),
            Value::String(v.as_str().unwrap_or_default().replace("{url}", url)),
        );
    }
    Value::Object(out)
}

impl Runtime {
    /// `plugin.resolve_link {url}`: read-only. Runs nothing.
    pub(crate) fn plugin_resolve_link(&self, p: &Value) -> CallResult {
        let url = p["url"]
            .as_str()
            .ok_or_else(|| err("invalid_params", "url is required"))?;
        if url.is_empty() || url.len() > MAX_URL || url.chars().any(char::is_control) {
            return Err(err(
                "invalid_params",
                format!("url must be 1..{MAX_URL} characters without control characters"),
            ));
        }
        let handlers: Vec<(String, LinkHandler)> = {
            let pl = self.px().table.locked();
            pl.items
                .iter()
                .filter(|s| s.active)
                .flat_map(|s| {
                    s.manifest
                        .link_handlers
                        .iter()
                        .map(|h| (s.manifest.name.clone(), h.clone()))
                })
                .filter(|(_, h)| glob(&h.pattern, url))
                .collect()
        };
        let caller = access::current();
        let (mut matches, mut refused) = (vec![], vec![]);
        // A reply stays inside a control frame by construction: entries stop at a byte budget.
        let (mut size, mut truncated) = (0usize, false);
        for (plugin, h) in handlers {
            let params = params_for(&h, url);
            let entry = match self.gate(&caller, &h.action, &params) {
                Ok(()) => (
                    true,
                    json!({"plugin": plugin, "pattern": h.pattern, "action": h.action, "params": params}),
                ),
                Err(e) => (
                    false,
                    json!({"plugin": plugin, "pattern": h.pattern, "action": h.action, "code": e.code}),
                ),
            };
            size += entry.1.to_string().len();
            if size > MAX_REPLY {
                truncated = true;
                break;
            }
            if entry.0 { &mut matches } else { &mut refused }.push(entry.1);
        }
        Ok(
            json!({"url": url, "matches": matches, "refused": refused, "truncated": truncated,
            "note": "nothing was run; call the action yourself, under your own scope"}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_whole_text_with_star_runs() {
        assert!(glob("https://a.example/*", "https://a.example/x/y"));
        assert!(glob("https://a.example/*", "https://a.example/"));
        assert!(!glob("https://a.example/*", "https://b.example/x"));
        assert!(glob(
            "https://*.example/*/issues",
            "https://a.example/r/issues"
        ));
        assert!(!glob(
            "https://*.example/*/issues",
            "https://a.example/r/issuesX"
        ));
        assert!(glob("file:*", "file:/tmp/x"));
        assert!(glob("exact:one", "exact:one") && !glob("exact:one", "exact:one2"));
        assert!(!glob("ab*ba", "aba"), "the parts may not overlap");
        assert!(glob("ab*ba", "abba"));
    }

    #[test]
    fn handlers_are_validated() {
        let h = |pat: &str, act: &str| LinkHandler {
            pattern: pat.into(),
            action: act.into(),
            params: None,
        };
        assert!(validate(&[h("https://x/*", "pane.split")]).is_ok());
        for bad in [
            h("*", "pane.split"),
            h("https://x/*", "Pane Split"),
            h("HTTPS://x", "a.b"),
            h("https://x/\n", "a.b"),
        ] {
            assert!(validate(&[bad]).is_err());
        }
        assert!(validate(&vec![h("https://x/*", "a.b"); MAX_HANDLERS + 1]).is_err());
    }
}
