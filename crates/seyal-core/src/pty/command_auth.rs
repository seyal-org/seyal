//! An enrolled shell reads a private one-shot file before it starts reporting.

use std::{
    fs::OpenOptions,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
};

pub(crate) const OPT_IN: &str = "SEYAL_COMMAND_REPORTS";
pub(super) const PATH: &str = "SEYAL_COMMAND_KEY_FILE";

pub(crate) struct CommandAuth {
    pub(crate) key: String,
    pub(crate) path: PathBuf,
}

impl CommandAuth {
    pub(super) fn create() -> io::Result<Self> {
        let key = crate::private::random_hex(24)?;
        let name = crate::private::random_hex(12)?;
        let path = std::env::temp_dir().join(format!("sy-report-{name}"));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        let auth = Self { key, path };
        writeln!(file, "{}", auth.key)?;
        Ok(auth)
    }
}

impl Drop for CommandAuth {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn command_results_bootstrap_is_private_and_removed_on_drop() {
        let auth = CommandAuth::create().unwrap();
        assert_eq!(
            auth.path.metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::read_to_string(&auth.path).unwrap(),
            format!("{}\n", auth.key)
        );
        let path = auth.path.clone();
        drop(auth);
        assert!(!path.exists());
    }
}
