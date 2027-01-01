//! The places a pane or a tab can move to, as one list (the picker behind Cmd+I, the pane and tab
//! menus and the palette). Pure data: the window reads the layout into [`Layout`], this module
//! orders the destinations and says what `layout.move` is asked. Nothing here moves anything.

use serde_json::{Value, json};

use super::palette;

/// A pane of a tab, as the picker words it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PaneRef {
    pub id: String,
    pub title: String,
    /// The pane's own name, without where it sits beside a pane of the same name.
    pub base: String,
}

/// A tab of any workspace.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct TabRef {
    pub id: String,
    pub workspace_id: String,
    pub title: String,
    pub panes: Vec<PaneRef>,
    /// The program that gives the tab its icon.
    pub process: Option<String>,
}

/// What the picker knows about the layout now.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Layout {
    pub workspaces: Vec<(String, String)>,
    pub tabs: Vec<TabRef>,
}

/// The thing that moves.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Source {
    Pane(String),
    Tab(String),
}

impl Source {
    pub(super) fn json(&self) -> Value {
        match self {
            Self::Pane(pane) => json!({"kind":"pane","pane":pane}),
            Self::Tab(tab) => json!({"kind":"tab","tab":tab}),
        }
    }
}

const NEW_TAB: &str = "New tab";
const IN_TAB: &str = "In this tab";
const OTHER_TAB: &str = "Another tab";
const OTHER_WORKSPACE: &str = "Another workspace";
const NEW_WORKSPACE: &str = "New workspace";

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Entry {
    pub section: &'static str,
    pub title: String,
    pub detail: String,
    /// The `destination` of `layout.move`.
    pub destination: Value,
    pub reason: Option<&'static str>,
    /// What the notice says once it is done.
    pub done: String,
    /// The small picture and the words under the preview.
    pub shape: Shape,
    pub caption: String,
    /// The program whose icon leads a tab row.
    pub process: Option<String>,
}

/// How the moved pane sits afterwards, for the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shape {
    Whole,
    Beside(&'static str),
    Tab,
    Workspace,
}

impl Shape {
    /// The rectangles of the picture in a unit box: (rect, is the moved one).
    pub(super) fn picture(self) -> Vec<([f32; 4], bool)> {
        match self {
            Self::Whole | Self::Tab | Self::Workspace => vec![([0.0, 0.0, 1.0, 1.0], true)],
            Self::Beside("right") => vec![
                ([0.0, 0.0, 0.47, 1.0], false),
                ([0.53, 0.0, 0.47, 1.0], true),
            ],
            Self::Beside("left") => vec![
                ([0.0, 0.0, 0.47, 1.0], true),
                ([0.53, 0.0, 0.47, 1.0], false),
            ],
            Self::Beside("bottom") => vec![
                ([0.0, 0.0, 1.0, 0.44], false),
                ([0.0, 0.56, 1.0, 0.44], true),
            ],
            Self::Beside(_) => vec![
                ([0.0, 0.0, 1.0, 0.44], true),
                ([0.0, 0.56, 1.0, 0.44], false),
            ],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct MovePick {
    pub source: Source,
    /// The moved thing's name.
    pub name: String,
    pub entries: Vec<Entry>,
}

fn panes(count: usize) -> String {
    if count == 1 {
        "1 pane".into()
    } else {
        format!("{count} panes")
    }
}

impl MovePick {
    /// The destinations for `source`, or why there is nothing to move.
    pub(super) fn new(layout: &Layout, source: Source) -> Result<Self, &'static str> {
        let home = match &source {
            Source::Pane(id) => layout
                .tabs
                .iter()
                .find(|tab| tab.panes.iter().any(|pane| &pane.id == id)),
            Source::Tab(id) => layout.tabs.iter().find(|tab| &tab.id == id),
        }
        .ok_or("That is no longer open.")?;
        let moved_pane = match &source {
            Source::Pane(id) => home.panes.iter().find(|pane| &pane.id == id),
            Source::Tab(_) => None,
        };
        let name = moved_pane.map_or_else(|| home.title.clone(), |pane| pane.title.clone());
        let lone = matches!(source, Source::Pane(_)) && home.panes.len() == 1;
        let mut entries = Vec::new();
        if let Source::Pane(_) = source {
            let index = layout
                .tabs
                .iter()
                .filter(|tab| tab.workspace_id == home.workspace_id)
                .position(|tab| tab.id == home.id)
                .map_or(0, |at| at + 1);
            entries.push(Entry {
                section: NEW_TAB,
                title: "New tab".into(),
                detail: "Next to this tab".into(),
                destination: json!({"kind":"new_tab","workspace":home.workspace_id,"index":index}),
                reason: lone.then_some("It is the only pane in its tab."),
                done: format!("{name} has its own tab"),
                shape: Shape::Whole,
                caption: format!("{name}, in a tab of its own"),
                process: None,
            });
            for other in home.panes.iter().filter(|pane| Some(*pane) != moved_pane) {
                for (word, edge, half) in [
                    ("Right of", "right", "right half"),
                    ("Below", "bottom", "bottom half"),
                    ("Left of", "left", "left half"),
                    ("Above", "top", "top half"),
                ] {
                    entries.push(Entry {
                        section: IN_TAB,
                        title: format!("{word} {}", other.title),
                        detail: String::new(),
                        destination: json!({"kind":"beside","pane":other.id,"edge":edge}),
                        reason: None,
                        done: format!("{name} is {} {}", word.to_lowercase(), other.title),
                        shape: Shape::Beside(edge),
                        caption: format!("{name}, {half}"),
                        process: None,
                    });
                }
            }
        }
        for tab in layout.tabs.iter().filter(|tab| tab.id != home.id) {
            let elsewhere = tab.workspace_id != home.workspace_id;
            let workspace = layout
                .workspaces
                .iter()
                .find(|(id, _)| *id == tab.workspace_id)
                .map_or("", |(_, name)| name.as_str());
            entries.push(Entry {
                section: OTHER_TAB,
                title: tab.title.clone(),
                detail: if elsewhere {
                    format!("{workspace} \u{b7} {}", panes(tab.panes.len()))
                } else {
                    panes(tab.panes.len())
                },
                destination: json!({"kind":"tab","tab":tab.id}),
                reason: None,
                done: format!("{name} is in {}", tab.title),
                shape: Shape::Tab,
                caption: format!("{name}, into {}", tab.title),
                process: tab.process.clone(),
            });
        }
        if let Source::Tab(_) = source {
            for (id, workspace) in layout
                .workspaces
                .iter()
                .filter(|(id, _)| *id != home.workspace_id)
            {
                let count = layout.tabs.iter().filter(|t| &t.workspace_id == id).count();
                entries.push(Entry {
                    section: OTHER_WORKSPACE,
                    title: workspace.clone(),
                    detail: if count == 1 {
                        "1 tab".into()
                    } else {
                        format!("{count} tabs")
                    },
                    destination: json!({"kind":"new_tab","workspace":id,"index":count}),
                    reason: None,
                    done: format!("{name} is in {workspace}"),
                    shape: Shape::Workspace,
                    caption: format!("{name}, into {workspace}"),
                    process: None,
                });
            }
        }
        let taken = |candidate: &str| layout.workspaces.iter().any(|(_, n)| n == candidate);
        // A pane names its workspace as it is named, not by where it sits beside a namesake.
        let base = moved_pane.map_or_else(|| name.clone(), |pane| pane.base.clone());
        let mut workspace = base.clone();
        let mut number = 2;
        while taken(&workspace) {
            workspace = format!("{base} {number}");
            number += 1;
        }
        entries.push(Entry {
            section: NEW_WORKSPACE,
            title: "New workspace".into(),
            detail: format!("Named {workspace}"),
            destination: json!({"kind":"new_workspace","name":workspace}),
            reason: (matches!(source, Source::Tab(_)) && layout.tabs.len() == 1
                || lone && layout.tabs.len() == 1)
                .then_some("It is all there is in this workspace."),
            done: format!("{name} has its own workspace"),
            shape: Shape::Workspace,
            caption: format!("{name}, in a workspace of its own"),
            process: None,
        });
        Ok(Self {
            source,
            name,
            entries,
        })
    }

    /// The heading the picker shows: "Move Write refund tests to".
    pub(super) fn heading(&self) -> String {
        format!("Move {} to", self.name)
    }

    /// One row per destination that matches `query`, with the section name on the first of each
    /// group. `pick` is the entry's position.
    pub(super) fn rows(&self, query: &str) -> Vec<Value> {
        let query = palette::normalize(query);
        let mut rows = Vec::new();
        let mut last = "";
        for (at, entry) in self.entries.iter().enumerate() {
            let text = palette::normalize(&format!(
                "{} {} {}",
                entry.title, entry.detail, entry.section
            ));
            if !query.is_empty() && !query.split(' ').all(|word| text.contains(word)) {
                continue;
            }
            let available = entry.reason.is_none();
            let mut row = json!({
                "name": format!("move:{at}"),
                "title": entry.title,
                "description": if available { entry.detail.as_str() } else { "" },
                "available": available,
                "reason": entry.reason,
                "pick": at,
                "mover_tab": entry.shape == Shape::Tab,
                "process": entry.process,
            });
            let alone = matches!(entry.section, NEW_TAB | NEW_WORKSPACE);
            if entry.section != last && !alone {
                row["section"] = json!(entry.section);
                last = entry.section;
            }
            rows.push(row);
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(id: &str, title: &str) -> PaneRef {
        PaneRef {
            id: id.into(),
            title: title.into(),
            base: title.into(),
        }
    }

    fn layout() -> Layout {
        Layout {
            workspaces: vec![("w1".into(), "shop".into()), ("w2".into(), "ops".into())],
            tabs: vec![
                TabRef {
                    id: "t1".into(),
                    workspace_id: "w1".into(),
                    title: "Add refunds".into(),
                    panes: vec![pane("p1", "Add refunds"), pane("p2", "Write refund tests")],
                    process: None,
                },
                TabRef {
                    id: "t2".into(),
                    workspace_id: "w1".into(),
                    title: "shop".into(),
                    panes: vec![pane("p3", "shop")],
                    process: None,
                },
                TabRef {
                    id: "t3".into(),
                    workspace_id: "w2".into(),
                    title: "staging".into(),
                    panes: vec![pane("p4", "a"), pane("p5", "b")],
                    process: None,
                },
            ],
        }
    }

    fn sections(rows: &[Value]) -> Vec<(&str, &str)> {
        rows.iter()
            .filter_map(|r| Some((r["section"].as_str()?, r["title"].as_str()?)))
            .collect()
    }

    #[test]
    fn a_pane_can_go_to_a_new_tab_beside_a_pane_another_tab_or_a_new_workspace() {
        let pick = MovePick::new(&layout(), Source::Pane("p2".into())).unwrap();
        assert_eq!(pick.heading(), "Move Write refund tests to");
        let rows = pick.rows("");
        assert_eq!(
            sections(&rows),
            [
                ("In this tab", "Right of Add refunds"),
                ("Another tab", "shop"),
            ]
        );
        let titles: Vec<_> = rows.iter().map(|r| r["title"].as_str().unwrap()).collect();
        assert_eq!(
            &titles[1..5],
            [
                "Right of Add refunds",
                "Below Add refunds",
                "Left of Add refunds",
                "Above Add refunds"
            ]
        );
        assert_eq!(
            pick.entries[0].destination,
            json!({"kind":"new_tab","workspace":"w1","index":1})
        );
        assert_eq!(
            pick.entries[2].destination,
            json!({"kind":"beside","pane":"p1","edge":"bottom"})
        );
        assert_eq!(rows[5]["description"], "1 pane");
        assert_eq!(rows[6]["description"], "ops \u{b7} 2 panes");
        assert_eq!(pick.source.json(), json!({"kind":"pane","pane":"p2"}));
    }

    #[test]
    fn a_lone_pane_has_no_new_tab_and_the_reason_is_shown() {
        let pick = MovePick::new(&layout(), Source::Pane("p3".into())).unwrap();
        let rows = pick.rows("");
        assert_eq!(rows[0]["available"], false);
        assert_eq!(rows[0]["reason"], "It is the only pane in its tab.");
        assert!(rows.iter().all(|r| r["section"] != "In this tab"));
        assert!(
            rows.iter()
                .all(|r| r["title"] != "shop" || r["section"].is_null())
        );
    }

    #[test]
    fn a_tab_goes_into_another_tab_another_workspace_or_a_new_one() {
        let pick = MovePick::new(&layout(), Source::Tab("t2".into())).unwrap();
        assert_eq!(pick.heading(), "Move shop to");
        let rows = pick.rows("");
        assert_eq!(
            sections(&rows),
            [("Another tab", "Add refunds"), ("Another workspace", "ops"),]
        );
        assert_eq!(
            pick.entries[2].destination,
            json!({"kind":"new_tab","workspace":"w2","index":1})
        );
        // The workspace already named "shop" is never reused.
        assert_eq!(
            pick.entries.last().unwrap().destination,
            json!({"kind":"new_workspace","name":"shop 2"})
        );
        assert_eq!(pick.source.json(), json!({"kind":"tab","tab":"t2"}));
    }

    #[test]
    fn typing_narrows_the_list_and_keeps_each_section_heading_on_its_first_row() {
        let pick = MovePick::new(&layout(), Source::Pane("p2".into())).unwrap();
        let rows = pick.rows("stag");
        assert_eq!(sections(&rows), [("Another tab", "staging")]);
        assert_eq!(rows[0]["pick"], 6);
        assert!(pick.rows("nothing like this").is_empty());
    }

    #[test]
    fn a_long_name_is_kept_whole_and_a_gone_source_is_said() {
        let mut big = layout();
        big.tabs[0].panes[1].title = "w".repeat(300);
        let pick = MovePick::new(&big, Source::Pane("p2".into())).unwrap();
        assert!(pick.heading().len() > 300);
        assert_eq!(
            MovePick::new(&layout(), Source::Pane("gone".into())),
            Err("That is no longer open.")
        );
    }
}
