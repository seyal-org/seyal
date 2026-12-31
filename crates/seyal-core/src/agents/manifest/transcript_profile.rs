use serde::{Deserialize, Serialize};

/// Which lines of a provider transcript are assistant messages: the value at `path` (object
/// keys, outermost first) equals `equals`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptSelect {
    pub path: Vec<String>,
    pub equals: String,
}

/// Where the text of a selected line is: the value at `path` is either a string or a list of
/// items; an item whose `type` is one of `item_types` contributes its string `field`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptText {
    pub path: Vec<String>,
    pub item_types: Vec<String>,
    pub field: String,
}

/// Optional exact turn identity carried on transcript lines. A reply can be inferred only when
/// the line's provider session and turn key equal an independently accepted HookJoin identity.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptReplyProfile {
    pub session_path: Vec<String>,
    pub turn_path: Vec<String>,
}

/// A transcript outcome linked to its provider settlement hook.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptOutcomeProfile {
    pub event: String,
    pub anchor_field: String,
    pub record: TranscriptSelect,
    /// A newer turn-start record makes the preceding outcome obsolete.
    pub started: TranscriptSelect,
    /// Identifies a hook receipt and its event when tracing an answerless rejection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook_event: Option<Vec<String>>,
    pub anchor_id: Vec<String>,
    pub anchor_parent: Vec<String>,
    pub answer_id: Vec<String>,
    pub turn_id: Vec<String>,
    pub reason: Vec<String>,
    pub completed: String,
    pub failed: Vec<String>,
    pub completed_when: TranscriptSelect,
}

/// How `thread.transcript` reads a provider file or invokes a provider export on demand.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptProfile {
    /// Allowed directories for a file source. `~` is the home directory.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<String>,
    /// Export argv ending with the bound provider session as one argument.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    /// JSON document path to its messages. Absent selects JSONL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub messages_path: Option<Vec<String>>,
    /// Identity in the document or first JSONL record. Files without it use their basename.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_path: Option<Vec<String>>,
    /// Exact path relative to a file root, with a whole `{session}` directory component.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_file: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<TranscriptOutcomeProfile>,
    pub select: TranscriptSelect,
    pub text: TranscriptText,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<TranscriptReplyProfile>,
}
