//! A receipt for entries created by this installation whose list header omits the command.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::{NAME, names_entry};
use crate::{
    agents::manifest::{KindManifest, McpOwnership},
    private,
    runtime::Runtime,
    statelock::{self, Claim, StateLock},
};

pub(crate) struct Receipt {
    directory: PathBuf,
    install: PathBuf,
    _lock: StateLock,
}

impl Receipt {
    pub(crate) fn open(kind: &KindManifest, executable: &Path) -> Result<Option<Self>, String> {
        let Some(source) = &kind.mcp_ownership else {
            return Ok(None);
        };
        let executable_here =
            std::fs::canonicalize(std::env::current_exe().map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        // The bundled service links to the outer app's executable from its helper bundle.
        let install = std::fs::canonicalize(executable_here.with_file_name("seyal-term"))
            .unwrap_or(executable_here)
            .parent()
            .ok_or("cannot resolve the Seyal installation")?
            .to_owned();
        let scope = serde_json::to_vec(&(
            executable.as_os_str().as_encoded_bytes(),
            &kind.mcp_list,
            &kind.mcp_add,
            &kind.mcp_remove,
            source,
            std::env::var_os("HOME")
                .as_deref()
                .map(std::ffi::OsStr::as_encoded_bytes),
            config_path(source)
                .as_deref()
                .map(|path| path.as_os_str().as_encoded_bytes()),
        ))
        .map_err(|e| e.to_string())?;
        let key = format!("{:x}", Sha256::digest(scope));
        let directory = Runtime::default_state_dir().join("mcp-ownership").join(key);
        private::create_dir(&directory).map_err(|e| e.to_string())?;
        let lock = match statelock::acquire_with(&directory, false).map_err(|e| e.message)? {
            Claim::Held(lock) => lock,
            Claim::Unavailable(why) => return Err(why),
            Claim::Lost => return Err("MCP ownership lock lost".into()),
        };
        Ok(Some(Self {
            directory,
            install,
            _lock: lock,
        }))
    }

    fn path(&self) -> PathBuf {
        self.directory.join("receipt")
    }

    pub(crate) fn clear(&self) -> std::io::Result<()> {
        match std::fs::remove_file(self.path()) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
            Ok(()) => std::fs::File::open(&self.directory)?.sync_all(),
        }
    }

    pub(crate) fn record(
        &self,
        source: &McpOwnership,
        listing: &str,
        launch: &[String],
    ) -> std::io::Result<()> {
        let value = self
            .fingerprint(source, listing, Some(launch))
            .ok_or_else(|| std::io::Error::other("the registered command could not be verified"))?;
        private::write_durable(&self.path(), value.as_bytes())
    }

    pub(crate) fn matches(&self, source: &McpOwnership, listing: &str) -> bool {
        self.fingerprint(source, listing, None)
            .is_some_and(|expected| {
                private::read_owned_regular(&self.path(), 64)
                    .is_ok_and(|bytes| bytes == expected.as_bytes())
            })
    }

    fn fingerprint(
        &self,
        source: &McpOwnership,
        listing: &str,
        launch: Option<&[String]>,
    ) -> Option<String> {
        if listing.lines().filter(|line| names_entry(line)).count() != 1 {
            return None;
        }
        let mut lines = listing.lines();
        let header = lines.find(|line| names_entry(line))?;
        let evidence = match source {
            McpOwnership::IndentedCommand { scope_suffix } => {
                let command = lines.next()?;
                if !header.trim_end().ends_with(scope_suffix)
                    || !command.starts_with("  ")
                    || !command.trim().starts_with('/')
                    || launch.is_some_and(|argv| argv.join(" ") != command.trim())
                {
                    return None;
                }
                command.trim().as_bytes().to_vec()
            }
            McpOwnership::UserConfig { servers, .. } => {
                let bytes = private::read_bounded(&config_path(source)?, 1 << 20).ok()?;
                let config: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
                let entry = config.get(servers)?.get(NAME)?;
                if let Some(argv) = launch {
                    let (command, args) = argv.split_first()?;
                    if entry.get("command")?.as_str()? != command
                        || entry
                            .get("args")
                            .map_or(!args.is_empty(), |value| *value != serde_json::json!(args))
                    {
                        return None;
                    }
                }
                serde_json::to_vec(entry).ok()?
            }
        };
        let mut digest = Sha256::new();
        digest.update(self.install.as_os_str().as_encoded_bytes());
        digest.update([0]);
        // The opaque user-config header names the entry's scope. Indented listings include
        // transient connection and tool counts in the header.
        if matches!(source, McpOwnership::UserConfig { .. }) {
            digest.update(header.trim().as_bytes());
            digest.update([0]);
        }
        digest.update(evidence);
        Some(format!("{:x}", digest.finalize()))
    }
}

fn config_path(source: &McpOwnership) -> Option<PathBuf> {
    let McpOwnership::UserConfig {
        home_override,
        home_directory,
        file,
        ..
    } = source
    else {
        return None;
    };
    let directory = std::env::var_os(home_override)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(home_directory)))?;
    directory.is_absolute().then(|| directory.join(file))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// A person's entry that only changes the command's defaults still removes what Seyal
    /// registered; one that registers differently does not inherit evidence about another form.
    #[test]
    fn an_override_keeps_ownership_evidence_only_with_the_same_registration() {
        let stock = crate::agents::manifest::Manifest::builtin();
        let mut checked = 0;
        for (kind, profile) in stock
            .kinds
            .iter()
            .filter(|(_, k)| k.mcp_ownership.is_some())
        {
            let load = |entry: serde_json::Value| {
                let mut store = crate::agents::manifest::Store::default();
                let overlay = json!({"version": 1, "kinds": {(kind): entry}});
                store.load(&overlay.to_string(), "test", None).unwrap();
                store.active.manifest.kinds[kind].mcp_ownership.clone()
            };
            assert_eq!(
                load(json!({"command": profile.command})),
                profile.mcp_ownership,
                "{kind}"
            );
            let other = json!(["other", "add", "{name}", "{launch...}"]);
            assert_eq!(
                load(json!({"command": profile.command, "mcp_add": other})),
                None,
                "{kind}"
            );
            checked += 1;
        }
        assert!(checked > 0);
    }
}
