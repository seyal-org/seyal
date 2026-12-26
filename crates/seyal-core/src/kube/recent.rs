//! The contexts and namespaces `kube.open_pane` opened, kept on this computer in
//! `kube-recent.json` so they can be offered again. Names only. The Remote pack's state holds
//! the file and its raw items (`remote::list_file`); they are checked here.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{MAX_NAME, View, namespace_ok};
use crate::remote::list_file::Raw;
use crate::runtime::Runtime;
use crate::sync::LockExt;

const MAX_ITEMS: usize = 30;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Item {
    pub context: String,
    #[serde(default)]
    pub namespace: Option<String>,
    #[serde(default)]
    pub last_ms: u64,
}

impl Item {
    /// What `kube.open_pane` accepts.
    fn valid(&self) -> bool {
        !self.context.is_empty()
            && self.context.len() <= MAX_NAME
            && !self.context.contains('\0')
            && self.namespace.as_deref().is_none_or(namespace_ok)
    }
}

/// The usable items, newest first, each pair once, at most [`MAX_ITEMS`].
fn items(raw: &[Value]) -> Vec<Item> {
    let read = raw.iter().filter_map(|i| Item::deserialize(i).ok());
    order(read.filter(Item::valid).collect())
}

fn order(mut items: Vec<Item>) -> Vec<Item> {
    items.sort_by_key(|i| std::cmp::Reverse(i.last_ms));
    let mut seen = std::collections::HashSet::new();
    items.retain(|i| seen.insert((i.context.clone(), i.namespace.clone())));
    items.truncate(MAX_ITEMS);
    items
}

/// Adds the pair, or moves it to the front. A frozen or unwritable file drops the change:
/// nothing here may fail an open that already happened.
fn note(store: &mut Raw, context: &str, namespace: Option<&str>, now: u64) {
    let mut next = items(&store.1);
    next.retain(|i| i.context != context || i.namespace.as_deref() != namespace);
    next.insert(
        0,
        Item {
            context: context.into(),
            namespace: namespace.map(Into::into),
            last_ms: now,
        },
    );
    let next: Vec<Value> = order(next).iter().map(|i| json!(i)).collect();
    if store.0.write(&next).is_ok() {
        store.1 = next;
    }
}

impl Runtime {
    /// A pane was opened on `context`, in `namespace` if one was chosen.
    pub(super) fn kube_remember(&self, context: &str, namespace: Option<&str>) {
        let now = crate::platform::now_ms();
        note(&mut self.rx().kube_recent.locked(), context, namespace, now);
    }

    /// The remembered items whose context `view` still lists.
    pub(super) fn kube_recent(&self, view: &View) -> Vec<Item> {
        let mut items = items(&self.rx().kube_recent.locked().1);
        items.retain(|i| {
            view.context(&i.context)
                .is_some_and(|c| c.unusable.is_none())
        });
        items
    }
}

/// The most a reply can carry, with every name at its cap.
#[cfg(test)]
pub(super) fn largest(name: &str) -> Vec<Item> {
    let item = Item {
        context: name.into(),
        namespace: Some("n".repeat(63)),
        last_ms: u64::MAX,
    };
    vec![item; MAX_ITEMS]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = crate::test_support::unique_dir(name);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const FILE: &str = "kube-recent.json";

    fn load(d: &std::path::Path, handed_off: Option<&str>) -> Raw {
        crate::remote::list_file::kube_recent(Some(d), handed_off)
    }

    fn pairs(r: &Raw) -> Vec<(String, Option<String>)> {
        items(&r.1)
            .into_iter()
            .map(|i| (i.context, i.namespace))
            .collect()
    }

    fn pair(context: &str, namespace: Option<&str>) -> (String, Option<String>) {
        (context.into(), namespace.map(Into::into))
    }

    #[test]
    fn thirty_at_most_and_a_repeat_moves_up() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("kube-recent-cap");
        let mut r = load(&d, None);
        for n in 0..31 {
            note(&mut r, &format!("c{n}"), None, n);
        }
        assert_eq!(r.1.len(), 30);
        assert_eq!(pairs(&r)[0], pair("c30", None));
        assert!(!pairs(&r).contains(&pair("c0", None)), "the oldest went");
        // A context that differs only in case is another one.
        note(&mut r, "C5", None, 99);
        assert!(pairs(&r).contains(&pair("c5", None)));
        note(&mut r, "c5", None, 100);
        note(&mut r, "c5", Some("web"), 101);
        assert_eq!(
            pairs(&r)[..3],
            [pair("c5", Some("web")), pair("c5", None), pair("C5", None)]
        );
        assert_eq!(r.1.len(), 30);
        assert_eq!(load(&d, None).1, r.1);
        let mode = std::fs::metadata(d.join(FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = crate::test_support::remove_own(&d);
    }

    #[test]
    fn a_corrupt_file_is_set_aside_and_a_newer_one_is_left_alone() {
        let d = dir("kube-recent-bad");
        let file = d.join(FILE);
        std::fs::write(&file, "{not json").unwrap();
        let mut r = load(&d, None);
        assert!(r.1.is_empty() && !file.exists());
        let aside = std::fs::read_dir(&d)
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| e.file_name().to_string_lossy().contains(".corrupt-"));
        assert!(aside);
        note(&mut r, "dev", None, 1);
        assert!(file.exists());

        let newer = r#"{"version":2,"items":[{"context":"dev"}]}"#;
        std::fs::write(&file, newer).unwrap();
        let mut r = load(&d, None);
        note(&mut r, "prod", None, 2);
        assert!(r.1.is_empty());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), newer);

        // Entries that `kube.open_pane` would refuse are dropped; a handoff stops writes.
        let mixed = format!(
            r#"{{"version":1,"items":[{{"context":""}},{{"context":"{}"}},{{"context":"a","namespace":"Bad_NS"}},{{"context":"ok","last_ms":3}}]}}"#,
            "n".repeat(MAX_NAME + 1)
        );
        std::fs::write(&file, &mixed).unwrap();
        let mut r = load(&d, Some("handed"));
        assert_eq!(pairs(&r), [pair("ok", None)]);
        note(&mut r, "prod", None, 4);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), mixed);
        r.0.thaw("handed");
        note(&mut r, "prod", None, 4);
        assert_eq!(pairs(&r), [pair("prod", None), pair("ok", None)]);
        let _ = crate::test_support::remove_own(&d);
    }
}
