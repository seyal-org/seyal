//! The part of a tree fingerprint that covers untracked files (HNB-01): shared by the review,
//! verification and gate evidence so none of them stays "fresh" after untracked code changes.

use std::path::Path;

use crate::{proto::ErrorBody, runtime::err};

/// Most untracked files, and bytes per file, a fingerprint covers (HNB-01).
const UNTRACKED_FILES: usize = 5000;
const UNTRACKED_FILE_BYTES: u64 = 8 << 20;

/// Adds the names and contents of the untracked files in `listed` (`ls-files -z` output) to `h`.
/// Fails closed: past the caps, or a file that cannot be read as a regular file, there is no
/// fingerprint, so evidence made on it is never taken as fresh.
pub(crate) fn hash_untracked(
    h: &mut sha2::Sha256,
    dir: &Path,
    listed: &str,
) -> Result<(), ErrorBody> {
    use sha2::Digest;
    let names: Vec<&str> = listed.split('\0').filter(|f| !f.is_empty()).collect();
    if names.len() > UNTRACKED_FILES {
        return Err(err(
            "too_large",
            format!("more than {UNTRACKED_FILES} untracked files: no fingerprint of this tree"),
        ));
    }
    for f in names {
        h.update((f.len() as u64).to_le_bytes());
        h.update(f.as_bytes());
        let p = dir.join(f);
        // A link is hashed by what it points at, not followed.
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
            h.update(b"link\0");
            h.update(
                std::fs::read_link(&p)
                    .map(|t| t.to_string_lossy().into_owned())
                    .unwrap_or_default()
                    .as_bytes(),
            );
            continue;
        }
        let buf = crate::private::read_regular(&p, UNTRACKED_FILE_BYTES + 1).ok_or_else(|| {
            err(
                "io",
                format!(
                    "untracked {f} cannot be read as a regular file: no fingerprint of this tree"
                ),
            )
        })?;
        if buf.len() as u64 > UNTRACKED_FILE_BYTES {
            return Err(err(
                "too_large",
                format!(
                    "untracked {f} is over {UNTRACKED_FILE_BYTES} bytes: no fingerprint of this tree"
                ),
            ));
        }
        h.update((buf.len() as u64).to_le_bytes());
        h.update(&buf);
    }
    Ok(())
}
