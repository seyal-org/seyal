//! Local plugin marketplace (SCRIPT-020): a pinned index file, hash-verified manifests and an
//! approval-gated install. No network by default: an index is a file under an authorized root and
//! entries name manifest files beside it.
//!
//! Trust chain: an admin pins the index by the SHA-256 they obtained out of band
//! (`market.index`). Every use re-reads the index and refuses it if its hash no longer matches the
//! pin. Each entry carries the SHA-256 of its manifest file; the manifest is read once, hashed and
//! parsed from the same bytes. Install only *stages* the plugin: that creates the ordinary
//! approval request, and nothing runs until someone holding `approve` answers it and the plugin is
//! activated. Limit: this is hash pinning, not asymmetric signatures: whoever you trust to give you
//! the index hash is the root of trust. Publishing and remote discovery are not implemented.

use crate::sync::LockExt;
use std::{path::Path, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::runtime::str_arg;
use crate::{
    plugins::Manifest,
    proto::ErrorBody,
    runtime::{ActionSpec, CallResult, Runtime, err},
};

const MAX_INDEX: u64 = 256 << 10;
const MAX_MANIFEST: u64 = 64 << 10;
const MAX_ENTRIES: usize = 500;

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "market.index",
        description: "Pin a local marketplace index file: {path (inside an authorized root), sha256}. The file must hash to sha256 now and at every later use. URLs are refused (no network)",
        scope: "admin",
        params: "{path, sha256}",
    },
    ActionSpec {
        name: "market.list",
        description: "Entries of the pinned index (name, version, description, manifest hash) with whether each is staged. Re-verifies the index hash first",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "market.install",
        description: "Stage one index entry as a plugin after verifying its manifest hash. This only creates the approval request (plugin.stage); activate after it is approved",
        scope: "control",
        params: "{name, version?:string}",
    },
    ActionSpec {
        name: "market.unpin",
        description: "Forget the pinned index (installed plugins are untouched; use plugin.remove)",
        scope: "admin",
        params: "{}",
    },
];

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Data {
    pub path: Option<String>,
    pub sha256: Option<String>,
}

#[derive(Deserialize, Clone)]
struct Entry {
    name: String,
    version: String,
    #[serde(default)]
    description: String,
    /// Manifest file, relative to the index's directory, no `..`.
    file: String,
    sha256: String,
}

#[derive(Deserialize)]
struct Index {
    entries: Vec<Entry>,
}

fn is_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Reads at most `max` bytes of a regular file (no symlink swap: the caller canonicalized).
fn read_capped(f: std::fs::File, max: u64) -> Result<Vec<u8>, ErrorBody> {
    use std::io::Read;
    let mut b = vec![];
    f.take(max + 1)
        .read_to_end(&mut b)
        .map_err(|_| err("not_found", "file is not readable"))?;
    if b.len() as u64 > max {
        return Err(err("too_large", format!("file exceeds {max} bytes")));
    }
    Ok(b)
}

pub(crate) fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| dispatch(rt, m, p))
}

/// The pinned index, re-read and re-verified now: (directory, entries).
fn load(rt: &Arc<Runtime>) -> Result<(std::path::PathBuf, Vec<Entry>), ErrorBody> {
    let pin = rt.plugins_file().d.locked().market.clone();
    let (Some(path), Some(sha)) = (pin.path, pin.sha256) else {
        return Err(err("not_configured", "no index is pinned (market.index)"));
    };
    let bytes = read_capped(rt.open_read(&path)?, MAX_INDEX)?;
    if crate::work::sha256_hex(&bytes) != sha {
        return Err(err(
            "hash_mismatch",
            "the index no longer matches its pinned sha256; refusing it",
        ));
    }
    let idx: Index = serde_json::from_slice(&bytes)
        .map_err(|e| err("invalid_index", format!("index is not valid: {e}")))?;
    if idx.entries.len() > MAX_ENTRIES {
        return Err(err("invalid_index", "too many entries"));
    }
    let dir = std::path::Path::new(&path)
        .parent()
        .ok_or_else(|| err("invalid_index", "index has no directory"))?
        .to_path_buf();
    Ok((dir, idx.entries))
}

fn dispatch(rt: &Arc<Runtime>, m: &str, p: Value) -> CallResult {
    match m {
        "market.index" => {
            let path = str_arg(&p, "path")?;
            if path.contains("://") {
                return Err(err(
                    "denied",
                    "only local files are supported (no network marketplace)",
                ));
            }
            let sha = str_arg(&p, "sha256")?.to_ascii_lowercase();
            if !is_hex(&sha) {
                return Err(err("invalid_params", "sha256 must be 64 hex characters"));
            }
            let full = rt.authorize_read(path)?;
            if crate::work::sha256_hex(&read_capped(rt.open_read(path)?, MAX_INDEX)?) != sha {
                return Err(err("hash_mismatch", "the file does not match the sha256"));
            }
            rt.plugins_file().edit()?.market = Data {
                path: Some(full.to_string_lossy().into_owned()),
                sha256: Some(sha),
            };
            rt.plugins_file().commit()?;
            let (_, entries) = load(rt)?;
            Ok(json!({"pinned": true, "entries": entries.len()}))
        }
        "market.unpin" => {
            rt.plugins_file().edit()?.market = Data::default();
            rt.plugins_file().commit()?;
            Ok(json!({"pinned": false}))
        }
        "market.list" => {
            let (_, entries) = load(rt)?;
            let staged: Vec<(String, String)> = rt
                .px()
                .table
                .locked()
                .items
                .iter()
                .map(|s| (s.manifest.name.clone(), s.manifest.version.clone()))
                .collect();
            Ok(json!({"entries": entries.iter().map(|e| json!({
                "name": e.name, "version": e.version, "description": e.description,
                "sha256": e.sha256, "staged": staged.contains(&(e.name.clone(), e.version.clone()))}))
                .collect::<Vec<_>>()}))
        }
        "market.install" => {
            let name = str_arg(&p, "name")?;
            let version = p["version"].as_str();
            let (dir, entries) = load(rt)?;
            let e = entries
                .iter()
                .filter(|e| e.name == name)
                .find(|e| version.is_none_or(|v| v == e.version))
                .ok_or_else(|| {
                    let description = match version {
                        Some(version) => {
                            format!("no entry {name} with version {version} in the index")
                        }
                        None => format!("no entry {name} in the index"),
                    };
                    err("not_found", description)
                })?;
            if !is_hex(&e.sha256) {
                return Err(err(
                    "invalid_index",
                    "entry sha256 is not 64 hex characters",
                ));
            }
            let rel = Path::new(&e.file);
            if rel.is_absolute()
                || rel
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Err(err("invalid_index", "entry file must be a relative path"));
            }
            // Canonicalize, then require the result to stay inside the index directory.
            let file = std::fs::canonicalize(dir.join(rel))
                .map_err(|_| err("not_found", "entry manifest file is missing"))?;
            if !file.starts_with(&dir) {
                return Err(err(
                    "denied",
                    "entry manifest is outside the index directory",
                ));
            }
            let bytes = read_capped(rt.open_read(&file.to_string_lossy())?, MAX_MANIFEST)?;
            if crate::work::sha256_hex(&bytes) != e.sha256.to_ascii_lowercase() {
                return Err(err(
                    "hash_mismatch",
                    "the manifest does not match the hash in the index",
                ));
            }
            let manifest: Manifest = serde_json::from_slice(&bytes)
                .map_err(|e| err("invalid_manifest", format!("manifest is not valid: {e}")))?;
            if manifest.name != e.name || manifest.version != e.version {
                return Err(err(
                    "invalid_manifest",
                    "manifest name/version differ from the index entry",
                ));
            }
            let staged = rt.call("plugin.stage", json!({"manifest": manifest}))?;
            Ok(
                json!({"staged": true, "plugin": e.name, "version": e.version,
                "request": staged["request"], "active": false,
                "next": "approve the request (scope approve), then plugin.activate"}),
            )
        }
        _ => Err(err("unknown_method", format!("no action {m}"))),
    }
}
