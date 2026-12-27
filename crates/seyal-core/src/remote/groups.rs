//! `host.rename_group`: one new group name for every saved host that has the old one, without
//! dropping the environment label the config file gives the group (CONN-004).

use serde::Deserialize;
use serde_json::{Value, json};

use super::{environments, profile};
use crate::runtime::{CallResult, Runtime, err};
use crate::sync::LockExt;

impl Runtime {
    pub(super) fn host_rename_group(&self, p: Value) -> CallResult {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Rename {
            from: String,
            to: String,
        }
        let a: Rename = crate::runtime::params(p)?;
        // Refused as given, as `host.edit` does.
        if super::ssh_text::holds_hidden(&a.to, true) {
            return Err(err("invalid_params", super::ssh_text::HIDDEN));
        }
        let (from, to) = (a.from.trim(), a.to.trim());
        if !profile::valid_group(to) {
            return Err(err("invalid_params", profile::group_rule()));
        }
        // Groups compare without case, as `host.list` filters them.
        let of = |x: &profile::Profile| {
            x.group
                .as_deref()
                .is_some_and(|g| environments::same_group(g, from))
        };
        let st = self.rx();
        let mut h = st.edit_hosts()?;
        if let Some(why) = st.hosts_frozen.locked().as_ref() {
            return Err(err("io", why.clone()));
        }
        if !h.profiles.iter().any(of) {
            return Err(err("not_found", "no saved host is in that group"));
        }
        if from == to {
            return Ok(json!({"renamed": 0}));
        }
        // Each host's own spelling is asked about, all before any is changed.
        for group in h
            .profiles
            .iter()
            .filter(|x| of(x))
            .filter_map(|x| x.group.as_deref())
        {
            self.keeps_group_label(group, to)?;
        }
        let mut renamed = 0;
        for x in h.profiles.iter_mut().filter(|x| of(x)) {
            if x.group.as_deref() != Some(to) {
                x.group = Some(to.to_owned());
                renamed += 1;
            }
        }
        if renamed > 0 {
            st.save_hosts(&h);
        }
        Ok(json!({"renamed": renamed}))
    }

    /// Refuses a rename after which a host would lose the label its group has now.
    fn keeps_group_label(&self, from: &str, to: &str) -> Result<(), crate::proto::ErrorBody> {
        let labels = self.labels();
        let lists = |l: &environments::Label, group: &str| {
            l.groups.iter().any(|g| environments::same_group(g, group))
        };
        // The label that applies is the first that lists the group.
        let now = environments::for_host(&labels, None, Some(from));
        let moves = now.is_some() && now != environments::for_host(&labels, None, Some(to));
        let lost = labels
            .iter()
            .find(|l| lists(l, from) && !lists(l, to))
            .or_else(|| {
                labels
                    .iter()
                    .find(|l| moves && Some(&l.name) == now.as_ref())
            });
        match lost {
            None => Ok(()),
            Some(l) => Err(err(
                "protected_target",
                format!(
                    "The {} label covers the group \"{from}\" in your config file ([environments.{}] groups). Add \"{to}\" there first, so the rename does not drop the label",
                    l.display, l.name
                ),
            )),
        }
    }
}
