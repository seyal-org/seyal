//! Accessibility tree → the compact text an agent reads and acts on:
//!
//! ```text
//! - heading "Sign in" [level=1] [ref=e1]
//! - form
//!   - textbox "Email" [required] [ref=e2]
//!   - button "Continue" [disabled] [ref=e3]
//! ```
//!
//! Layout-only nodes (generic containers, inline boxes, unnamed paragraphs) are flattened, text
//! that repeats its parent's name is dropped, and only elements an agent would act on or orient by
//! get a ref. Pure: the caller decides what a ref is called.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

/// Roles an agent can act on; these always get a ref.
pub const INTERACTIVE: &[&str] = &[
    "button",
    "link",
    "textbox",
    "searchbox",
    "checkbox",
    "radio",
    "combobox",
    "listbox",
    "option",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "tab",
    "switch",
    "slider",
    "spinbutton",
    "treeitem",
    "textarea",
    "ComboBoxMenuButton",
    "PopUpButton",
    "DisclosureTriangle",
];
/// Roles worth a ref for orientation (scrolling to, reading, waiting for).
const REF_EXTRA: &[&str] = &["heading", "img", "image", "dialog", "alertdialog", "alert"];
/// Structural roles printed even without a name, because their children read better inside them.
const STRUCTURE: &[&str] = &[
    "main",
    "navigation",
    "banner",
    "contentinfo",
    "complementary",
    "form",
    "search",
    "region",
    "dialog",
    "alertdialog",
    "list",
    "listitem",
    "table",
    "row",
    "cell",
    "columnheader",
    "rowheader",
    "menu",
    "menubar",
    "tablist",
    "tabpanel",
    "tree",
    "grid",
    "radiogroup",
    "toolbar",
    "article",
    "alert",
    "status",
    "figure",
];
/// Never printed; their children are.
const TRANSPARENT: &[&str] = &[
    "generic",
    "none",
    "presentation",
    "InlineTextBox",
    "LineBreak",
    "RootWebArea",
    "WebArea",
    "Iframe",
    "IframePresentational",
    "LayoutTable",
    "LayoutTableRow",
    "LayoutTableCell",
];
const STATES: &[&str] = &[
    "checked", "disabled", "expanded", "selected", "pressed", "required", "readonly", "invalid",
    "focused", "modal",
];
const MAX_NAME: usize = 100;

pub struct Opts {
    pub interactive_only: bool,
    pub max_lines: usize,
}

pub struct Rendered {
    pub text: String,
    pub lines: usize,
    pub refs: usize,
    /// Something was left out: past the line limit, or nested too deeply.
    pub truncated: bool,
    /// Branches nested past the depth cap were skipped.
    pub too_deep: bool,
}

fn s<'a>(v: &'a Value, path: &[&str]) -> &'a str {
    let mut v = v;
    for p in path {
        v = &v[*p];
    }
    v.as_str().unwrap_or("")
}

fn quote(text: &str) -> String {
    let t: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = t.chars().take(MAX_NAME).collect();
    if t.chars().count() > MAX_NAME {
        out.push('…');
    }
    format!("\"{}\"", out.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn is_interactive(role: &str) -> bool {
    INTERACTIVE.contains(&role)
}

struct Walk<'a, F> {
    by_id: HashMap<&'a str, &'a Value>,
    opts: &'a Opts,
    ref_for: F,
    out: Vec<String>,
    refs: usize,
    /// The line limit is reached: nothing more is printed.
    full: bool,
    too_deep: bool,
    /// Node ids on the current root-to-node path: bounds recursion depth and breaks `childIds`
    /// cycles, so a hostile or malformed tree cannot overflow the stack (it can nest tens of
    /// thousands deep).
    path: HashSet<&'a str>,
}

/// Hard cap on accessibility-tree nesting. Real pages nest at most a few dozen; far beyond that is
/// malformed or hostile. Bounds the recursion so the walk cannot overflow the thread stack.
const MAX_DEPTH: usize = 1000;

impl<'a, F: FnMut(i64) -> Option<String>> Walk<'a, F> {
    fn children(&mut self, node: &'a Value, depth: usize, parent_name: &str) {
        let Some(ids) = node["childIds"].as_array() else {
            return;
        };
        if self.path.len() >= MAX_DEPTH {
            self.too_deep = true;
            return;
        }
        for id in ids {
            if self.full {
                return;
            }
            let Some(i) = id.as_str() else { continue };
            // A childId that points back to an ancestor on the current path would recurse forever.
            if self.path.contains(i) {
                continue;
            }
            if let Some(child) = self.by_id.get(i).copied() {
                self.path.insert(i);
                self.node(child, depth, parent_name);
                self.path.remove(i);
            }
        }
    }

    fn emit(&mut self, line: String) {
        if self.out.len() >= self.opts.max_lines {
            self.full = true;
        } else {
            self.out.push(line);
        }
    }

    fn node(&mut self, node: &'a Value, depth: usize, parent_name: &str) {
        let role = s(node, &["role", "value"]);
        let name = s(node, &["name", "value"]);
        if node["ignored"] == true || TRANSPARENT.contains(&role) {
            return self.children(node, depth, parent_name);
        }
        if role == "StaticText" {
            let dup = name.trim().is_empty() || parent_name.contains(name.trim());
            if !self.opts.interactive_only && !dup {
                self.emit(format!("{}- text {}", "  ".repeat(depth), quote(name)));
            }
            return;
        }
        let interactive = is_interactive(role);
        let structural = STRUCTURE.contains(&role);
        let named = !name.trim().is_empty();
        let shown = if self.opts.interactive_only {
            interactive
        } else {
            interactive || structural || named || REF_EXTRA.contains(&role)
        };
        if !shown {
            return self.children(node, depth, parent_name);
        }
        let mut line = format!("{}- {role}", "  ".repeat(depth));
        if named {
            line.push(' ');
            line.push_str(&quote(name));
        }
        if let Some(props) = node["properties"].as_array() {
            for p in props {
                let pname = s(p, &["name"]);
                let v = &p["value"]["value"];
                if pname == "level" {
                    line.push_str(&format!(" [level={v}]"));
                } else if STATES.contains(&pname) && (v == true || v == "true" || v == "mixed") {
                    if v == "mixed" {
                        line.push_str(&format!(" [{pname}=mixed]"));
                    } else {
                        line.push_str(&format!(" [{pname}]"));
                    }
                }
            }
        }
        let value = match &node["value"]["value"] {
            Value::String(v) => v.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        if !value.is_empty() && value != name {
            line.push_str(&format!(" value={}", quote(&value)));
        }
        if (interactive || REF_EXTRA.contains(&role))
            && let Some(backend) = node["backendDOMNodeId"].as_i64()
            && let Some(name) = (self.ref_for)(backend)
        {
            line.push_str(&format!(" [ref={name}]"));
            self.refs += 1;
        }
        self.emit(line);
        let next = if self.opts.interactive_only {
            depth
        } else {
            depth + 1
        };
        self.children(node, next, name);
    }
}

/// Renders `nodes` (as returned by the browser's full accessibility tree) from its root. An element
/// `ref_for` has no ref for is shown without one.
pub fn render(
    nodes: &[Value],
    opts: &Opts,
    ref_for: impl FnMut(i64) -> Option<String>,
) -> Rendered {
    let by_id: HashMap<&str, &Value> = nodes
        .iter()
        .filter_map(|n| Some((n["nodeId"].as_str()?, n)))
        .collect();
    let root = nodes
        .iter()
        .find(|n| n.get("parentId").is_none())
        .or(nodes.first());
    let mut w = Walk {
        by_id,
        opts,
        ref_for,
        out: vec![],
        refs: 0,
        full: false,
        too_deep: false,
        path: HashSet::new(),
    };
    if let Some(root) = root {
        w.node(root, 0, "");
    }
    Rendered {
        lines: w.out.len(),
        text: w.out.join("\n"),
        refs: w.refs,
        truncated: w.full || w.too_deep,
        too_deep: w.too_deep,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn n(
        id: &str,
        parent: Option<&str>,
        role: &str,
        name: &str,
        kids: &[&str],
        backend: i64,
    ) -> Value {
        let mut v = json!({"nodeId": id, "role": {"value": role}, "name": {"value": name},
            "childIds": kids, "backendDOMNodeId": backend, "ignored": false});
        if let Some(p) = parent {
            v["parentId"] = json!(p);
        }
        v
    }

    fn tree() -> Vec<Value> {
        let mut btn = n("4", Some("2"), "button", "Save \"now\"", &["5"], 40);
        btn["properties"] = json!([{"name": "disabled", "value": {"value": true}},
                                   {"name": "focusable", "value": {"value": true}}]);
        let mut h = n("3", Some("2"), "heading", "Title", &["6"], 30);
        h["properties"] = json!([{"name": "level", "value": {"value": 1}}]);
        let mut tb = n("7", Some("2"), "textbox", "Email", &[], 70);
        tb["value"] = json!({"value": "a@b.c"});
        vec![
            n("1", None, "RootWebArea", "Page", &["2"], 1),
            n("2", Some("1"), "generic", "", &["3", "4", "7", "8"], 2),
            h,
            btn,
            n("5", Some("4"), "StaticText", "Save \"now\"", &[], 50),
            n("6", Some("3"), "StaticText", "Title", &[], 60),
            tb,
            n("8", Some("2"), "StaticText", "Plain words", &[], 80),
        ]
    }

    #[test]
    fn renders_compact_lines_with_refs_and_states() {
        let r = render(
            &tree(),
            &Opts {
                interactive_only: false,
                max_lines: 100,
            },
            |b| Some(format!("e{b}")),
        );
        assert_eq!(
            r.text,
            "- heading \"Title\" [level=1] [ref=e30]\n\
             - button \"Save \\\"now\\\"\" [disabled] [ref=e40]\n\
             - textbox \"Email\" value=\"a@b.c\" [ref=e70]\n\
             - text \"Plain words\""
        );
        assert_eq!(r.refs, 3);
    }

    #[test]
    fn interactive_only_and_line_cap() {
        let r = render(
            &tree(),
            &Opts {
                interactive_only: true,
                max_lines: 1,
            },
            |b| Some(format!("e{b}")),
        );
        assert_eq!(r.text, "- button \"Save \\\"now\\\"\" [disabled] [ref=e40]");
        assert!(r.truncated);
    }

    #[test]
    fn a_very_deep_or_cyclic_tree_cannot_overflow_the_stack() {
        // A chain far deeper than MAX_DEPTH: the walk must stop at the cap, not recurse to the end.
        let depth = MAX_DEPTH + 500;
        let mut nodes = vec![n("0", None, "RootWebArea", "Page", &["1"], 0)];
        for i in 1..depth {
            let child = (i + 1).to_string();
            let mut v = n(
                Box::leak(i.to_string().into_boxed_str()),
                Some(Box::leak((i - 1).to_string().into_boxed_str())),
                "button",
                "x",
                &[],
                i as i64,
            );
            if i + 1 < depth {
                v["childIds"] = json!([child]);
            }
            nodes.push(v);
        }
        let r = render(
            &nodes,
            &Opts {
                interactive_only: false,
                max_lines: usize::MAX,
            },
            |b| Some(format!("e{b}")),
        );
        assert!(r.truncated, "a tree deeper than the cap is truncated");
        assert!(
            r.lines <= MAX_DEPTH + 1,
            "recursion stopped at the cap: {} lines",
            r.lines
        );

        // A childIds cycle must not loop forever.
        let cyc = vec![
            n("a", None, "RootWebArea", "Page", &["b"], 1),
            n("b", Some("a"), "button", "B", &["a"], 2),
        ];
        let r = render(
            &cyc,
            &Opts {
                interactive_only: false,
                max_lines: 100,
            },
            |b| Some(format!("e{b}")),
        );
        assert!(
            r.text.contains("button"),
            "the cycle rendered its one real node and stopped"
        );
    }

    #[test]
    fn one_branch_past_the_depth_cap_does_not_end_the_walk() {
        let depth = MAX_DEPTH + 50;
        let mut nodes = vec![
            n("root", None, "RootWebArea", "Page", &["1", "after"], 0),
            n("after", Some("root"), "button", "after", &[], 7),
        ];
        for i in 1..depth {
            let child = (i + 1).to_string();
            let kids: &[&str] = if i + 1 < depth {
                &[child.as_str()]
            } else {
                &[]
            };
            nodes.push(n(
                &i.to_string(),
                Some("root"),
                "generic",
                "",
                kids,
                i as i64,
            ));
        }
        let r = render(
            &nodes,
            &Opts {
                interactive_only: false,
                max_lines: 100,
            },
            |b| Some(format!("e{b}")),
        );
        assert!(r.text.contains("\"after\""), "{}", r.text);
        assert!(r.truncated);
    }
}
