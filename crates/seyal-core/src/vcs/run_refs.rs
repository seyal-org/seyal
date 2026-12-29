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
    let absent = after
        .iter()
        .filter(|(name, _)| !before.contains_key(*name))
        .map(|(name, id)| (name.clone(), id.len()))
        .collect::<BTreeMap<_, _>>();
    verify(common, run, before, &absent)?;
    // Input contains only generated ref paths and complete object ids. Git verifies the
    // previously recorded target of each name before any change within this repo commits.
    let mut batch = String::new();
    for (name, old) in before {
        let reference = super::private_ref(format_args!("runs/{run}/{name}"));
        batch.push_str(&match after.get(name) {
            Some(new) if new == old => format!("verify {reference} {old}\n"),
            Some(new) => format!("update {reference} {new} {old}\n"),
            None => format!("delete {reference} {old}\n"),
        });
    }
    for (name, new) in after.iter().filter(|(name, _)| !before.contains_key(*name)) {
        let reference = super::private_ref(format_args!("runs/{run}/{name}"));
        // create is still the atomic absent-key compare-and-swap after the explicit check.
        batch.push_str(&format!("create {reference} {new}\n"));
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

/// Verify an exact bounded set of private names, including names required to be absent.
pub(crate) fn verify(
    common: &Path,
    run: &str,
    expected: &BTreeMap<String, String>,
    absent: &BTreeMap<String, usize>,
) -> io::Result<()> {
    if run.len() != 32
        || !run.bytes().all(|c| c.is_ascii_hexdigit())
        || expected.iter().any(|(n, id)| !valid_leaf(n) || !oid(id))
        || absent
            .iter()
            .any(|(n, len)| !valid_leaf(n) || !matches!(len, 40 | 64))
        || expected.keys().any(|n| absent.contains_key(n))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut batch = String::new();
    for (name, old) in expected {
        batch.push_str(&format!(
            "verify {} {old}\n",
            super::private_ref(format_args!("runs/{run}/{name}"))
        ));
    }
    for name in absent.keys() {
        batch.push_str(&format!(
            "verify {}\n",
            super::private_ref(format_args!("runs/{run}/{name}"))
        ));
    }
    if batch.is_empty() {
        return Ok(());
    }
    let temp = super::TempIndex::new("ref-verify")?;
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
        return Err(io::Error::other("the private Git references changed"));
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

    #[test]
    fn create_checks_that_the_private_key_is_still_absent() {
        let dir = crate::test_support::unique_dir("run-ref-absence");
        std::fs::create_dir_all(&dir).unwrap();
        crate::vcs::git(&dir, &["init", "-q"], None).unwrap();
        crate::vcs::git(&dir, &["config", "user.name", "Test"], None).unwrap();
        crate::vcs::git(
            &dir,
            &["config", "user.email", "test@example.invalid"],
            None,
        )
        .unwrap();
        crate::vcs::git(&dir, &["commit", "--allow-empty", "-m", "one"], None).unwrap();
        let first = crate::vcs::git(&dir, &["rev-parse", "HEAD"], None).unwrap();
        crate::vcs::git(&dir, &["commit", "--allow-empty", "-m", "two"], None).unwrap();
        let second = crate::vcs::git(&dir, &["rev-parse", "HEAD"], None).unwrap();
        let run = "a".repeat(32);
        let absent = BTreeMap::new();
        let first_ref = BTreeMap::from([("base".to_owned(), first.clone())]);
        change(&dir, &run, &absent, &first_ref).unwrap();
        let second_ref = BTreeMap::from([("base".to_owned(), second)]);
        assert!(change(&dir, &run, &absent, &second_ref).is_err());
        verify(&dir, &run, &first_ref, &BTreeMap::new()).unwrap();
        let gone = BTreeMap::from([("base".to_owned(), first.len())]);
        assert!(verify(&dir, &run, &absent, &gone).is_err());
        let _ = crate::test_support::remove_own(&dir);
    }
}
