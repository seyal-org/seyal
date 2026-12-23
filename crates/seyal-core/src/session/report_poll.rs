//! The claim on the report file while one poll reads it.

use crate::sync::LockExt;
use std::sync::Mutex;

use super::Shared;

pub(crate) struct FileReportPoll<'a> {
    shared: &'a Mutex<Shared>,
    had_backlog: bool,
    complete_lines_remaining: Option<bool>,
}

impl<'a> FileReportPoll<'a> {
    /// Claims the report file for one reader; `None` while another poll is in flight.
    pub(super) fn begin(shared_lock: &'a Mutex<Shared>) -> Option<Self> {
        let mut shared = shared_lock.locked();
        if shared.reading_report_file {
            return None;
        }
        shared.reading_report_file = true;
        Some(Self {
            shared: shared_lock,
            had_backlog: shared.report_file_backlog,
            complete_lines_remaining: None,
        })
    }

    pub(crate) fn had_backlog(&self) -> bool {
        self.had_backlog
    }

    pub(crate) fn finish(mut self, complete_lines_remaining: bool) {
        self.complete_lines_remaining = Some(complete_lines_remaining);
    }
}

impl Drop for FileReportPoll<'_> {
    fn drop(&mut self) {
        let mut shared = self.shared.locked();
        if let Some(remaining) = self.complete_lines_remaining {
            shared.report_file_backlog = remaining;
        }
        shared.reading_report_file = false;
    }
}
