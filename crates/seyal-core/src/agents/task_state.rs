//! Shared task status and bounded untrusted-text projections.

use super::super::{manifest::redact, sanitize};

/// Statuses after which a task never changes again.
const TERMINAL: &[&str] = &[
    "done",
    "failed",
    "undelivered",
    "orphaned",
    "cancelled",
    "deadline",
    "dependency_failed",
    "suspended",
];

pub(crate) fn is_terminal(status: &str) -> bool {
    TERMINAL.contains(&status)
}

/// Longest result text kept on a task and returned by an await.
const RESULT_MAX: usize = 16 * 1024;

pub(crate) fn bounded(text: &str) -> String {
    sanitize(&redact(text).0, RESULT_MAX, true)
}
