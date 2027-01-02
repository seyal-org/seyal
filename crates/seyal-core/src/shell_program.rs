//! The `shell.program` setting: which program a new pane starts. Only an executable file that
//! can start is used; anything else is ignored, the login shell starts, and `config.issues`
//! says which value is ignored and why.

use std::path::{Path, PathBuf};

/// Why a value cannot be used, in words for the person.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Unusable(String);

impl std::fmt::Display for Unusable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for Unusable {
    fn from(reason: &str) -> Self {
        Self(reason.to_owned())
    }
}

/// The program to start for `value`, or the reason it cannot be used. An empty value is not a
/// problem: it asks for the login shell. A name without a folder is looked up in `PATH`.
pub(crate) fn resolve(value: &str) -> Result<Option<PathBuf>, Unusable> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let path = if value.contains('/') {
        if !value.starts_with('/') {
            return Err(
                "write the full path, starting with /; ~ and relative paths are not expanded"
                    .into(),
            );
        }
        PathBuf::from(value)
    } else {
        let found = std::env::var_os("PATH").and_then(|dirs| {
            std::env::split_paths(&dirs)
                .map(|d| d.join(value))
                .find(|p| p.is_file())
        });
        found.ok_or_else(|| {
            Unusable(format!(
                "{value} is not a program on PATH; write its full path"
            ))
        })?
    };
    let meta = std::fs::metadata(&path).map_err(|_| Unusable::from("nothing is there"))?;
    if !meta.is_file() {
        return Err("it is not a file".into());
    }
    if !executable(&meta) {
        return Err("the file is not executable".into());
    }
    if let Some(interpreter) = script_interpreter(&path)
        && !Path::new(&interpreter).is_file()
    {
        return Err(Unusable(format!(
            "its interpreter {interpreter} is missing"
        )));
    }
    Ok(Some(path))
}

#[cfg(unix)]
fn executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_: &std::fs::Metadata) -> bool {
    true
}

/// The interpreter named on the first line of a script (`#!/bin/sh -e`), if it is one.
fn script_interpreter(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut head = [0u8; 256];
    let n = std::fs::File::open(path).ok()?.read(&mut head).ok()?;
    let line = head[..n].strip_prefix(b"#!")?;
    let line = String::from_utf8_lossy(line.split(|b| *b == b'\n').next().unwrap_or_default())
        .into_owned();
    line.split_whitespace().next().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(dir: &Path, name: &str, body: &str, mode: u32) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
        p
    }

    #[test]
    fn only_an_executable_file_with_its_interpreter_is_used() {
        let dir = std::env::temp_dir().join(format!("seyal-shell-program-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let good = file(&dir, "good", "#!/bin/sh\nexec sh\n", 0o755);
        let plain_binary = file(&dir, "binary", "not a script", 0o755);
        let not_exec = file(&dir, "noexec", "#!/bin/sh\n", 0o644);
        let no_interp = file(&dir, "nointerp", "#!/no/such/interpreter\n", 0o755);
        assert_eq!(resolve(""), Ok(None));
        assert_eq!(resolve("  "), Ok(None));
        assert_eq!(resolve(good.to_str().unwrap()), Ok(Some(good.clone())));
        assert_eq!(
            resolve(plain_binary.to_str().unwrap()),
            Ok(Some(plain_binary))
        );
        assert_eq!(resolve("sh").map(|p| p.is_some()), Ok(true));
        for bad in [
            "/no/such/shell",
            "/bin/sh --login",
            "~/bin/zsh",
            "relative/zsh",
            "no-such-program-anywhere",
            dir.to_str().unwrap(),
            not_exec.to_str().unwrap(),
            no_interp.to_str().unwrap(),
            "/etc/hosts",
        ] {
            assert!(resolve(bad).is_err(), "{bad} was accepted");
        }
        let _ = crate::test_support::remove_own(&dir);
    }
}
