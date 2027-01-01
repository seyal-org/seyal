//! One-shot bootstrap for private shell reports. Only the shell, or its known bootstrap helper,
//! gets the credential. The path passed through the environment carries no authority.

use std::{
    io::{self, Write},
    os::unix::{fs::DirBuilderExt, net::UnixListener},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use rustix::event::{PollFd, PollFlags, Timespec, poll};

pub(super) const OPT_IN: &str = "SEYAL_COMMAND_REPORTS";
pub(super) const PATH: &str = "SEYAL_COMMAND_REPORT_SOCKET";

pub(super) struct CommandAuth {
    dir: PathBuf,
    pub(super) path: PathBuf,
    listener: UnixListener,
    key: String,
}

impl CommandAuth {
    pub(super) fn create() -> io::Result<Self> {
        let key = crate::private::random_hex(24)?;
        let name = crate::private::random_hex(12)?;
        let dir = std::env::temp_dir().join(format!("sy-report-{name}"));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let path = dir.join("s");
        let listener = match UnixListener::bind(&path) {
            Ok(listener) => listener,
            Err(err) => {
                let _ = std::fs::remove_dir(&dir);
                return Err(err);
            }
        };
        let auth = Self {
            dir,
            path,
            listener,
            key,
        };
        auth.listener.set_nonblocking(true)?;
        Ok(auth)
    }

    pub(super) fn deliver(self, shell: u32, helper: Option<PathBuf>) -> io::Result<String> {
        let key = self.key.clone();
        std::thread::Builder::new()
            .name("seyal-shell-report".into())
            .spawn(move || self.serve(shell, helper.as_deref()))?;
        Ok(key)
    }

    fn serve(&self, shell: u32, helper: Option<&Path>) {
        let until = Instant::now() + Duration::from_secs(2);
        let interval = Timespec {
            tv_sec: 0,
            tv_nsec: 30_000_000,
        };
        while Instant::now() < until {
            let mut fds = [PollFd::new(&self.listener, PollFlags::IN)];
            if poll(&mut fds, Some(&interval)).is_err() {
                break;
            }
            let Ok((mut stream, _)) = self.listener.accept() else {
                continue;
            };
            let trusted = crate::peer::peer_pid_of(&stream).is_some_and(|peer| {
                peer == shell
                    || (crate::platform::process::parent(peer) == Some(shell)
                        && helper.is_some()
                        && crate::platform::process::executable_path(peer).as_deref() == helper)
            });
            if trusted && crate::peer::peer_uid_of(&stream) == Some(crate::platform::sys::uid()) {
                let _ = stream.set_write_timeout(Some(Duration::from_millis(30)));
                let _ = writeln!(stream, "{}", self.key);
                break;
            }
        }
    }
}

impl Drop for CommandAuth {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_dir(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Read, os::unix::net::UnixStream};

    #[test]
    fn command_results_bootstrap_only_answers_the_expected_peer() {
        for expected in [0, std::process::id()] {
            let auth = CommandAuth::create().unwrap();
            let path = auth.path.clone();
            let key = auth.deliver(expected, None).unwrap();
            let mut client = UnixStream::connect(path).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            let mut answer = String::new();
            client.read_to_string(&mut answer).unwrap();
            if expected == 0 {
                assert!(answer.is_empty());
            } else {
                assert_eq!(answer.trim_end(), key);
            }
        }
    }
}
