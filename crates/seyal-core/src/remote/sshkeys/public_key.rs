//! Copy and fingerprint the public half of a listed SSH key.

use std::{os::unix::fs::MetadataExt, path::Path};

use serde::Deserialize;
use serde_json::{Value, json};

use super::super::install_key::{MAX_KEY_FILE, key_line};
use super::{KeyLine, expand, key_pairs, run_with_input};
use crate::runtime::{CallResult, Runtime, err, params};

const LINK: &str = "The public key file is a symbolic link.";
const HARD_LINK: &str = "The public key file has more than one hard link.";
const UNREADABLE: &str = "The public key must be a readable regular file.";
const TOO_LARGE: &str = "The public key file is larger than 16 KiB.";

pub(super) fn copy_unavailable(path: &Path) -> Option<&'static str> {
    let Ok(meta) = path.symlink_metadata() else {
        return Some(UNREADABLE);
    };
    if meta.file_type().is_symlink() {
        Some(LINK)
    } else if !meta.is_file() {
        Some(UNREADABLE)
    } else if meta.nlink() > 1 {
        Some(HARD_LINK)
    } else if meta.len() > MAX_KEY_FILE {
        Some(TOO_LARGE)
    } else {
        None
    }
}

impl Runtime {
    /// Copy the `.pub` beside a listed key using one bounded, no-follow read.
    pub(super) fn sshkey_public_key(&self, p: Value) -> CallResult {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Public {
            file: String,
        }
        let a: Public = params(p)?;
        let file = expand(&a.file);
        let (_, public) = key_pairs(&self.key_dir()?)
            .0
            .into_iter()
            .find(|(private, _)| *private == file)
            .ok_or_else(|| {
                err(
                    "invalid_params",
                    "file must be a private key that sshkey.list lists",
                )
            })?;
        if let Some(reason) = copy_unavailable(&public) {
            return Err(err("invalid_params", reason));
        }
        let bytes = crate::private::read_regular_if(&public, MAX_KEY_FILE + 1, |meta| {
            meta.nlink() <= 1
        })
        .map_err(|_| err("invalid_params", UNREADABLE))?;
        if bytes.len() as u64 > MAX_KEY_FILE {
            return Err(err("invalid_params", TOO_LARGE));
        }
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| err("invalid_params", "the public key file is not text"))?;
        let public_key = key_line(text).map_err(|reason| err("invalid_params", reason))?;
        let public_file = public.to_string_lossy().to_string();
        let keygen = self.tool("remote.ssh_keygen_path", "ssh-keygen");
        // Fingerprint the bytes already validated, so keygen does not reopen a replaceable path.
        let input = format!("{public_key}\n");
        let fingerprint = run_with_input(&keygen, &["-l", "-f", "-"], &[], Some(input.as_bytes()))
            .filter(|o| o.status == Some(0))
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .next()
                    .and_then(KeyLine::parse)
            })
            .ok_or_else(|| {
                err(
                    "invalid_params",
                    "ssh-keygen could not read the file as a public key",
                )
            })?
            .fingerprint;
        Ok(json!({"public_key": public_key, "fingerprint": fingerprint,
            "public_file": public_file}))
    }
}
