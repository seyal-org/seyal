use super::model::{Place, Workflow};
use sha2::{Digest, Sha256};

#[derive(Clone, Default, serde::Deserialize, serde::Serialize)]
pub(crate) struct Trust {
    accepted: std::collections::BTreeSet<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrustDecision {
    ShowCommands,
    AskProduction,
    Ready,
}
/// The file as it was parsed, without its real top-level `pinned` entry: pinning a workflow is
/// not a change of what it runs, so it neither asks for a new look at a project file nor forgets
/// the last answers. Nothing is cut from raw text: a `pinned` inside a string or a table, or one
/// that is not a yes or no, is part of the file like any other field, unknown fields included.
/// A file that does not parse stays as it is.
fn canonical(source: &str) -> String {
    let Ok(document) = toml_edit::Document::parse(source) else {
        return source.to_owned();
    };
    let mut document = document.into_mut();
    if document
        .get("pinned")
        .is_some_and(|item| item.as_bool().is_some())
    {
        document.remove("pinned");
    }
    document.to_string()
}

impl Trust {
    /// The caller must pass the canonical project identity, not a display label or file basename.
    pub(crate) fn identity(workflow: &Workflow, project: &str) -> String {
        let mut hash = Sha256::new();
        hash.update((project.len() as u64).to_be_bytes());
        hash.update(project.as_bytes());
        hash.update(match workflow.place() {
            Place::Mac => b"mac".as_slice(),
            Place::Project => b"project".as_slice(),
        });
        hash.update(canonical(workflow.source()).as_bytes());
        for step in workflow.steps() {
            hash.update((step.command.len() as u64).to_be_bytes());
            hash.update(step.command.as_bytes());
        }
        format!("{:x}", hash.finalize())
    }
    pub(crate) fn decision(
        &self,
        workflow: &Workflow,
        project: &str,
        production: bool,
    ) -> TrustDecision {
        if workflow.place() == Place::Project
            && !self.accepted.contains(&Self::identity(workflow, project))
        {
            TrustDecision::ShowCommands
        } else if production {
            TrustDecision::AskProduction
        } else {
            TrustDecision::Ready
        }
    }
    /// A reviewed exact revision only. Production confirmation is intentionally not cached.
    pub(crate) fn accept(&mut self, workflow: &Workflow, project: &str) {
        if workflow.place() == Place::Project {
            if self.accepted.len() == 512 {
                self.accepted.pop_first();
            }
            self.accepted.insert(Self::identity(workflow, project));
        }
    }
}
