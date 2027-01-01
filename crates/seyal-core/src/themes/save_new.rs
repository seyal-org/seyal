//! Create-only theme imports preserve the spelling and reserve names case-insensitively.

use std::path::Path;

use super::{MAX_SAVED, Runtime, TERM_THEMES, err};

impl Runtime {
    pub(super) fn create_theme(
        &self,
        dir: &Path,
        path: &Path,
        name: &str,
        contents: &[u8],
    ) -> Result<(), crate::proto::ErrorBody> {
        crate::private::create_dir(dir).map_err(|e| err("io", e.to_string()))?;
        // One lock for the case-insensitive name and quota checks. The exclusive write protects
        // the final path even against a writer that doesn't perform these checks.
        let folder = std::fs::File::open(dir).map_err(|e| err("io", e.to_string()))?;
        rustix::fs::flock(&folder, rustix::fs::FlockOperation::LockExclusive)
            .map_err(|e| err("io", e.to_string()))?;
        let conflict = || {
            err(
                "conflict",
                format!("“{name}” is already a theme. Choose a different name."),
            )
        };
        let existing = self.saved_themes();
        if existing
            .iter()
            .map(String::as_str)
            .chain(TERM_THEMES.iter().copied())
            .chain(["auto", "dark", "light"])
            .any(|n| n.eq_ignore_ascii_case(name))
        {
            return Err(conflict());
        }
        if existing.len() >= MAX_SAVED {
            return Err(err("busy", format!("at most {MAX_SAVED} saved themes")));
        }
        crate::private::write_durable_new(path, contents).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists
                && !crate::private::written_not_durable(&e)
            {
                conflict()
            } else {
                err("io", e.to_string())
            }
        })
    }
}
