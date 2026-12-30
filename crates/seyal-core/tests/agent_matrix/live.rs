//! Independently reported native runs. An evidence path must point to a nonempty fixture.
use super::{ACTIONS, dir, origin_mark};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path},
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default, rename = "record")]
    records: Vec<Record>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    action: String,
    cli_version: Option<String>,
    limitation: Option<String>,
    origin: String,
    seyal_commit: String,
    outcome: Outcome,
    evidence: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum Outcome {
    Passed,
    Partial,
    Blocked,
    Failed,
}

impl Outcome {
    fn label(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Partial => "partial",
            Self::Blocked => "blocked",
            Self::Failed => "failed",
        }
    }
}

#[derive(Default)]
pub(super) struct Live {
    successes: BTreeMap<String, BTreeSet<&'static str>>,
    pub details: String,
}

impl Live {
    pub fn load(kind: &str) -> Self {
        let folder = dir(kind);
        let records = match fs::read_to_string(folder.join("live.toml")) {
            Ok(text) => {
                validate(&folder, &text).unwrap_or_else(|error| panic!("{kind}/live.toml: {error}"))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(error) => panic!("{kind}/live.toml: {error}"),
        };
        Self::from_records(kind, records)
    }

    fn from_records(kind: &str, records: Vec<Record>) -> Self {
        let mut live = Self::default();
        for record in records {
            let origin = origin_mark(&record.origin);
            if record.outcome == Outcome::Passed {
                live.successes
                    .entry(record.action.clone())
                    .or_default()
                    .insert(origin);
            }
            let version = record.cli_version.as_ref().map_or_else(
                || "CLI version unrecorded".into(),
                |version| format!("CLI `{version}`"),
            );
            live.details += &format!(
                "- **{kind}, {}** {} ({origin}). {version}, Seyal `{}`, evidence `{}`.",
                record.action,
                record.outcome.label(),
                record.seyal_commit,
                record.evidence,
            );
            if let Some(limitation) = record.limitation {
                live.details += &format!(" {limitation}");
            }
            live.details.push('\n');
        }
        live
    }

    pub fn mark(&self, action: &str) -> Option<String> {
        let origins = self.successes.get(action)?;
        Some(format!(
            "L {}",
            origins.iter().copied().collect::<Vec<_>>().join("/")
        ))
    }
}

fn validate(folder: &Path, text: &str) -> Result<Vec<Record>, String> {
    let parsed: File = toml::from_str(text).map_err(|error| error.to_string())?;
    let root = folder.canonicalize().map_err(|error| error.to_string())?;
    let index = root.join("live.toml").canonicalize().ok();
    for record in &parsed.records {
        if !ACTIONS.contains(&record.action.as_str()) {
            return Err(format!("unknown action {}", record.action));
        }
        if !["account", "model", "stub-model", "no-account"].contains(&record.origin.as_str()) {
            return Err(format!("unknown origin {}", record.origin));
        }
        let valid_limitation = record.limitation.as_deref().is_some_and(|limitation| {
            !limitation.trim().is_empty() && !limitation.contains(['\n', '\r'])
        });
        if record.limitation.is_some() && !valid_limitation {
            return Err(format!(
                "{} needs a nonempty single-line limitation",
                record.action
            ));
        }
        match &record.cli_version {
            Some(version)
                if version.bytes().any(|byte| byte.is_ascii_digit())
                    && !version.contains(['`', '\n', '\r']) => {}
            None if record.outcome != Outcome::Passed && valid_limitation => {}
            _ => {
                return Err(format!(
                    "{} needs a CLI version containing a digit",
                    record.action
                ));
            }
        }
        if !(7..=40).contains(&record.seyal_commit.len())
            || !record
                .seyal_commit
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(format!("{} needs a Seyal commit hash", record.action));
        }
        let path = Path::new(&record.evidence);
        let valid_path = !record.evidence.is_empty()
            && record.evidence != "live.toml"
            && !record.evidence.contains(['`', '\n', '\r'])
            && path
                .components()
                .all(|part| matches!(part, Component::Normal(_)));
        if !valid_path
            || !root.join(path).canonicalize().is_ok_and(|file| {
                file.starts_with(&root)
                    && index.as_ref() != Some(&file)
                    && file.metadata().is_ok_and(|m| m.is_file() && m.len() != 0)
            })
        {
            return Err(format!(
                "{} needs nonempty evidence in its fixture directory: {}",
                record.action, record.evidence
            ));
        }
    }
    Ok(parsed.records)
}

#[test]
fn live_records_require_evidence_and_only_successes_get_a_mark() {
    let root = super::common::unique_dir("live-matrix");
    let record = r#"[[record]]
action = "answer"
cli_version = "1.2.3"
origin = "stub-model"
seyal_commit = "abcdef123"
outcome = "passed"
evidence = "approval.json"
"#;
    assert!(validate(&root, record).is_err());
    fs::write(root.join("approval.json"), []).unwrap();
    assert!(validate(&root, record).is_err());
    fs::write(root.join("approval.json"), "recorded approval").unwrap();
    assert!(validate(&root, &record.replace("1.2.3", "unrecorded")).is_err());
    assert_eq!(validate(&root, record).unwrap()[0].outcome, Outcome::Passed);
    assert!(validate(&root, &record.replace("approval.json", "../approval.json")).is_err());
    assert!(validate(&root, &record.replace("abcdef123", "unknown")).is_err());
    fs::write(root.join("live.toml"), record).unwrap();
    std::os::unix::fs::symlink("live.toml", root.join("alias.toml")).unwrap();
    assert!(validate(&root, &record.replace("approval.json", "alias.toml")).is_err());
    let partial = record.replace("passed", "partial");
    let result = Live::from_records("fixture", validate(&root, &partial).unwrap());
    assert_eq!(result.mark("answer"), None);
    assert!(result.details.contains("partial"));
    let without_version = record.replace("cli_version = \"1.2.3\"\n", "");
    assert!(validate(&root, &without_version).is_err());
    let unknown_partial = without_version.replace("passed", "partial");
    assert!(validate(&root, &unknown_partial).is_err());
    let qualified = format!("{unknown_partial}limitation = \"Version unavailable.\"\n");
    let result = Live::from_records("fixture", validate(&root, &qualified).unwrap());
    assert_eq!(result.mark("answer"), None);
    assert!(result.details.contains("CLI version unrecorded"));
    assert!(result.details.contains("Version unavailable."));
    let result = Live::from_records("fixture", validate(&root, record).unwrap());
    assert_eq!(result.mark("answer").as_deref(), Some("L M"));
    super::common::remove_own(&root).unwrap();
}
