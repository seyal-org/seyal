//! Compare-and-swap just one run's private Git references in one repository. The expected
//! object id is mandatory even for deletion. Neither symbolic refs nor HEAD are followed.

use crate::{childenv, gitsafe, private};
use std::{collections::BTreeMap, fs::File, io, path::Path};

pub(crate) fn oid(id: &str) -> bool {
    matches!(id.len(), 40 | 64)
        && id.bytes().all(|b| b.is_ascii_hexdigit())
        && id.bytes().any(|b| b != b'0')
}

fn valid_leaf(name: &str) -> bool {
    let leaf = if let Some(indexed) = name.strip_prefix("linked/") {
        let Some((index, leaf)) = indexed.split_once('/') else {
            return false;
        };
        if !index
            .parse::<u8>()
            .is_ok_and(|i| (1..=7).contains(&i) && i.to_string() == index)
        {
            return false;
        }
        leaf
    } else {
        name
    };
    matches!(leaf, "base" | "initial" | "head" | "end")
        || leaf.strip_prefix("rewritten/").is_some_and(oid)
}

pub(crate) fn change(
    common: &Path,
    run: &str,
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) -> io::Result<()> {
    if run.len() != 32
        || !run.bytes().all(|c| c.is_ascii_hexdigit())
        || before
            .iter()
            .chain(after)
            .any(|(name, id)| !valid_leaf(name) || !oid(id))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // Input contains only generated ref paths and complete object ids. Git verifies the
    // previously recorded target of each name before any change within this repo commits.
    let mut batch = String::new();
    for (name, old) in before {
        let reference = format!("refs/seyal/runs/{run}/{name}");
        batch.push_str(&match after.get(name) {
            Some(new) if new == old => format!("verify {reference} {old}\n"),
            Some(new) => format!("update {reference} {new} {old}\n"),
            None => format!("delete {reference} {old}\n"),
        });
    }
    for (name, new) in after.iter().filter(|(name, _)| !before.contains_key(*name)) {
        batch.push_str(&format!("create refs/seyal/runs/{run}/{name} {new}\n"));
    }
    if batch.is_empty() {
        return Ok(());
    }
    let temp = super::TempIndex::new("ref-transaction")?;
    private::write(&temp.idx, batch.as_bytes())?;
    let mut cmd = gitsafe::command(common, gitsafe::Profile::Read);
    cmd.args(["update-ref", "--no-deref", "--stdin"]);
    let output = childenv::run_output_from(
        cmd,
        File::open(&temp.idx)?.into(),
        childenv::LOCAL_TIMEOUT,
        8192,
    )?;
    if !output.complete || !output.success() {
        return Err(io::Error::other(
            "the private Git references could not be verified and updated",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_generated_private_leaves_and_complete_object_ids_are_valid() {
        for invalid in [
            "HEAD",
            "../heads/main",
            "linked/0/head",
            "linked/02/base",
            "linked/1/../HEAD",
            "rewritten/x",
            "base\nupdate refs/heads/main",
        ] {
            assert!(!valid_leaf(invalid));
        }
        assert!(valid_leaf("linked/1/end"));
        assert!(!oid(&"0".repeat(40)));
        assert!(oid(&"c".repeat(64)));
    }
}
