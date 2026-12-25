//! What pack state `Runtime` still holds: a list of members that may only shrink.

use std::collections::BTreeSet;

use super::{Tree, blank, disk_tree, mini};

/// What a `Runtime` field that once held pack state (some mixed with core state) still holds: the
/// field, the struct behind it (file and name) and every member of that struct with its type. The
/// lists may only shrink: a member that moves to its pack is taken off, and nothing is added,
/// renamed or given another type to hold more. A field that holds only core state may stay.
type HeldOnRuntime = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
);
const PACK_STATE_ON_RUNTIME: &[HeldOnRuntime] = &[
    // Core's agents, with the approval routes. What a pack keeps about one agent is in `Per.slots`,
    // which core only holds.
    ("ext", "agents/mod.rs", "Ext", &["inner: Mutex<Inner>"]),
    (
        "ext",
        "agents/mod.rs",
        "Inner",
        &[
            "per: HashMap<String, Per>",
            "manifest: manifest::Store",
            "pane_parent: HashMap<String, String>",
            "subagents: crate::activity::Subs",
            "observed: HashMap<String, crate::activity::Obs>",
            "approvals: approval::Routes",
            "probes: HashMap<String, Option<String>>",
        ],
    ),
    (
        "ext",
        "agents/mod.rs",
        "Per",
        &[
            "session: String",
            "child_pid: Option<u32>",
            "alias: Option<String>",
            "labels: BTreeMap<String, String>",
            "private: bool",
            "meta: BTreeMap<String, Meta>",
            "meta_seq: u64",
            "holder: Option<String>",
            "token: String",
            "report_path: Option<std::path::PathBuf>",
            "report_file_disabled: bool",
            "report_offset: u64",
            "report_file_epoch: u64",
            "report_seq: u64",
            "report_append_seq: u64",
            "report_done: bool",
            "control_path: Option<std::path::PathBuf>",
            "control_seq: u64",
            "turn: Option<String>",
            "cancel_acked: bool",
            "turns: u64",
            "reports_rejected: u64",
            "last_state: Option<String>",
            "saw_work: bool",
            "unread: bool",
            "settled_by: Option<(String, u64)>",
            "unread_by: Option<(String, u64)>",
            "snoozed_until: Option<u64>",
            "stopped_since: Option<u64>",
            "places: places::Places",
            "slots: crate::packs::slots::Slots",
        ],
    ),
    // Core's own file, live state, and all six files as `StoreFile` (no pack type).
    (
        "more",
        "runtime/families.rs",
        "State",
        &[
            "dir: Option<PathBuf>",
            "marker: Mutex<crate::store_schema::StoreStatus>",
            "core: Arc<Pack<CoreData>>",
            "files: [Arc<dyn StoreFile>; 6]",
            "power: crate::power::KeepAwake",
            "live: Mutex<integ::Live>",
            "rlive: Mutex<remote::Live>",
            "observed: std::sync::RwLock<std::collections::HashMap<String, &'static str>>",
            "history_gate: Mutex<()>",
            "history_epoch: std::sync::atomic::AtomicU64",
        ],
    ),
    (
        "sx",
        "runtime/scripting.rs",
        "State",
        &[
            "dir: Option<PathBuf>",
            "buffers: Mutex<paste::Buffers>",
            "modes: Mutex<HashMap<String, copymode::CopyMode>>",
            "config_keys: crate::lockrank::Ranked<BTreeMap<String, (String, usize)>>",
            "workspace_colors: Mutex<BTreeMap<String, String>>",
            "environments: Mutex<BTreeMap<String, crate::remote::environments::Spec>>",
            "config_stamp: Mutex<Option<(String, u128, u64, u64)>>",
            "config_keys_pending: Mutex<bool>",
            "config_issues: Mutex<Vec<Value>>",
            "started: Instant",
            "shutdown: Mutex<Option<Hook>>",
        ],
    ),
];

/// The members of `struct <name>` in `text`, each as `member: Type` with no visibility, attributes
/// or line breaks.
fn struct_members(text: &str, name: &str) -> Vec<String> {
    let code = blank(text);
    let head = format!("struct {name} {{");
    let Some((_, rest)) = code.split_once(&head) else {
        return vec![];
    };
    let (mut out, mut one, mut depth, mut prev) = (vec![], String::new(), 0i32, ' ');
    for c in rest.chars() {
        match c {
            '}' if depth == 0 => break,
            ',' if depth == 0 => out.push(std::mem::take(&mut one)),
            _ => {
                match c {
                    '(' | '[' | '{' | '<' => depth += 1,
                    ')' | ']' | '}' => depth -= 1,
                    // `->` closes nothing.
                    '>' if prev != '-' => depth -= 1,
                    _ => {}
                }
                one.push(c);
            }
        }
        prev = c;
    }
    out.push(one);
    out.iter()
        .map(|m| {
            let mut m = m.trim();
            while let Some(rest) = m.strip_prefix("#[") {
                m = rest.split_once(']').map_or("", |(_, r)| r).trim_start();
            }
            if let Some(rest) = m.strip_prefix("pub") {
                m = rest.trim_start();
                if let Some(rest) = m.strip_prefix('(') {
                    m = rest.split_once(')').map_or("", |(_, r)| r);
                }
            }
            // Wrapped by rustfmt or on one line: the same member.
            let one = m.split_whitespace().collect::<Vec<_>>().join(" ");
            one.replace("< ", "<").replace(", >", ">")
        })
        .filter(|m| !m.is_empty())
        .collect()
}

/// Differences between what `listed` allows and what the tree has.
fn held_on_runtime_problems(listed: &[HeldOnRuntime], t: &Tree) -> Vec<String> {
    let mut bad = vec![];
    let found = pack_fields_on_runtime(&t["runtime/mod.rs"]);
    let fields: BTreeSet<String> = listed.iter().map(|(f, ..)| f.to_string()).collect();
    for f in found.difference(&fields) {
        bad.push(format!(
            "Runtime.{f}: new pack state on Runtime; give it to its pack"
        ));
    }
    for f in fields.difference(&found) {
        bad.push(format!(
            "Runtime.{f} is gone or renamed: take it off the list"
        ));
    }
    for (field, file, name, members) in listed {
        let have = struct_members(t.get(*file).map_or("", |s| s.as_str()), name);
        for m in have.iter().filter(|m| !members.contains(&m.as_str())) {
            bad.push(format!(
                "Runtime.{field}: {name} in {file} holds `{m}`, which is not listed; state a pack owns belongs in the pack"
            ));
        }
        for m in members.iter().filter(|m| !have.iter().any(|h| h == *m)) {
            bad.push(format!(
                "Runtime.{field}: `{m}` is no longer in {name} ({file}); take it off the list"
            ));
        }
    }
    bad
}

/// Field names of `struct Runtime` whose type comes from a pack's own module.
fn pack_fields_on_runtime(text: &str) -> BTreeSet<String> {
    const PACK_MODULES: [&str; 5] = [
        "crate::agents::Ext",
        "crate::usage::",
        "crate::runtime::families::",
        "crate::runtime::scripting::",
        "crate::packs::",
    ];
    // `blank`, not `shipped`: a `#[cfg(test)]` field has no body for `shipped` to stop at.
    let code = blank(text);
    let body = code
        .split_once("pub struct Runtime {")
        .map(|(_, rest)| rest.split_once("\n}").map_or(rest, |(b, _)| b))
        .unwrap_or_default();
    body.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with("//"))
        .filter(|l| PACK_MODULES.iter().any(|m| l.contains(m)))
        .filter(|l| !l.contains("PackRegistry"))
        .filter_map(|l| l.split_once(':'))
        .map(|(name, _)| name.rsplit(' ').next().unwrap_or(name).to_string())
        .collect()
}

#[test]
fn pack_state_on_runtime_is_a_listed_debt_that_only_shrinks() {
    let bad = held_on_runtime_problems(PACK_STATE_ON_RUNTIME, &disk_tree());
    assert!(bad.is_empty(), "pack state on Runtime: {bad:#?}");
}

#[test]
fn mutation_a_new_renamed_or_widened_member_of_a_field_left_on_runtime_is_caught() {
    const LISTED: &[HeldOnRuntime] = &[(
        "more",
        "runtime/families.rs",
        "State",
        &[
            "core: Arc<Pack<CoreData>>",
            "live: Mutex<HashMap<String, u8>>",
        ],
    )];
    let check = |field: &str, body: &str| {
        let t = mini(&[
            (
                "runtime/mod.rs",
                &format!(
                    "pub struct Runtime {{\n    pub(crate) {field}: Arc<crate::runtime::families::State>,\n}}\n"
                ),
            ),
            (
                "runtime/families.rs",
                &format!("pub struct State {{\n{body}}}\n"),
            ),
        ]);
        held_on_runtime_problems(LISTED, &t)
    };
    let core = "    /// Core's, not a pack's.\n    pub(crate) core: Arc<Pack<CoreData>>,\n";
    let live =
        "    #[allow(dead_code)]\n    pub live: Mutex<\n        HashMap<String, u8>,\n    >,\n";
    // Formatting, comments, attributes and visibility are not changes.
    let ok = check("more", &format!("{core}{live}"));
    assert!(ok.is_empty(), "{ok:?}");
    // A pack's file put back beside core's.
    let added = check(
        "more",
        &format!(
            "{core}    live: Mutex<HashMap<String, u8>>,\n    review: Arc<Pack<ReviewData>>,\n"
        ),
    );
    assert!(
        added
            .iter()
            .any(|b| b.contains("review: Arc<Pack<ReviewData>>")),
        "{added:?}"
    );
    // The same data under another name, or the same name holding more.
    let renamed = check(
        "more",
        &format!("{core}    leases: Mutex<HashMap<String, u8>>,\n"),
    );
    assert_eq!(renamed.len(), 2, "{renamed:?}");
    let widened = check(
        "more",
        &format!("{core}    live: Mutex<(HashMap<String, u8>, Leases)>,\n"),
    );
    assert_eq!(widened.len(), 2, "{widened:?}");
    // The field on Runtime under another name.
    let field = check(
        "store",
        &format!("{core}    live: Mutex<HashMap<String, u8>>,\n"),
    );
    assert_eq!(field.len(), 2, "{field:?}");
}

#[test]
fn mutation_a_new_pack_field_on_runtime_is_caught() {
    let found = pack_fields_on_runtime(
        "pub struct Runtime {\n    #[cfg(test)]\n    hold: bool,\n    pub(crate) usage: crate::usage::Usage,\n    name: String,\n}\n",
    );
    assert_eq!(found, BTreeSet::from(["usage".to_string()]));
}

/// The real list and the real file, with pack state put back one member at a time: beside core's in
/// the shared struct, in the record of one agent, or behind the field's own lock.
#[test]
fn mutation_pack_state_put_back_into_core_agent_state_is_caught() {
    let base = disk_tree();
    for (at, member) in [
        ("struct Inner {", "tasks: HashMap<String, team::Task>"),
        ("struct Inner {", "plans: HashMap<String, ship::Plan>"),
        ("struct Per {", "grants: HashSet<String>"),
        ("struct Per {", "auto_cp: Option<std::path::PathBuf>"),
        ("struct Ext {", "team: Mutex<team::TeamState>"),
    ] {
        let mut t = base.clone();
        let file = t.get_mut("agents/mod.rs").unwrap();
        assert_eq!(file.matches(at).count(), 1, "{at}");
        *file = file.replace(at, &format!("{at}\n    pub {member},"));
        let bad = held_on_runtime_problems(PACK_STATE_ON_RUNTIME, &t);
        assert_eq!(bad.len(), 1, "{bad:?}");
        assert!(bad[0].contains(member), "{bad:?}");
    }
    // A slot given a pack's type is no longer opaque.
    let mut t = base;
    let file = t.get_mut("agents/mod.rs").unwrap();
    let opaque = "slots: crate::packs::slots::Slots";
    assert_eq!(file.matches(opaque).count(), 1);
    *file = file.replace(opaque, "slots: team::TeamSlot");
    assert_eq!(held_on_runtime_problems(PACK_STATE_ON_RUNTIME, &t).len(), 2);
}
