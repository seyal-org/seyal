//! Bounded view of Core's optional file evidence. The run identity is kept for sending.
use std::collections::BTreeMap;

use serde_json::Value;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::app) struct Contributor {
    pub agent: String,
    pub run_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::app) struct FileAttribution {
    pub contributors: Vec<Contributor>,
    changed_since: Option<bool>,
    more: bool,
    recipient_run: Option<Option<String>>,
}

impl FileAttribution {
    pub(in crate::app) fn recipient(&self, truncated: bool) -> Option<&Contributor> {
        if let Some(run) = &self.recipient_run {
            self.contributors
                .iter()
                .find(|c| Some(&c.run_id) == run.as_ref())
        } else {
            self.only_contributor()
                .filter(|_| !truncated && self.changed_since == Some(false))
        }
    }

    pub(in crate::app) fn only_contributor(&self) -> Option<&Contributor> {
        match self.contributors.as_slice() {
            [one] if !self.more => Some(one),
            _ => None,
        }
    }

    pub(in crate::app) fn marks(&self) -> impl Iterator<Item = &'static str> {
        let multiple = match (self.contributors.len(), self.more) {
            (2, false) => Some("Two agents"),
            (n, more) if n > 2 || more => Some("Multiple agents"),
            _ => None,
        };
        multiple
            .into_iter()
            .chain((self.changed_since == Some(true)).then_some("Changed since"))
    }
}

pub(super) fn read(value: &Value) -> BTreeMap<String, FileAttribution> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .take(256)
        .filter_map(|(path, value)| {
            let contributors: Vec<_> = value["agents"]
                .as_array()?
                .iter()
                .take(16)
                .filter_map(|agent| {
                    let name = agent["agent"].as_str()?;
                    let run = agent["run_id"].as_str()?;
                    if name.is_empty()
                        || name.len() > 160
                        || name.chars().any(char::is_control)
                        || run.len() != 32
                        || !run.bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        return None;
                    }
                    Some(Contributor {
                        agent: name.to_owned(),
                        run_id: run.to_owned(),
                    })
                })
                .collect();
            if path.is_empty() || path.len() > 512 || contributors.is_empty() {
                return None;
            }
            Some((
                path.clone(),
                FileAttribution {
                    contributors,
                    changed_since: value["changed_since"].as_bool(),
                    more: value["more"] == true,
                    recipient_run: value.get("recipient_run").map(|run| {
                        run.as_str()
                            .filter(|run| run.len() == 32)
                            .map(str::to_owned)
                    }),
                },
            ))
        })
        .collect()
}
