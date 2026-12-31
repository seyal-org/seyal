//! Process identity and working directories supplied by the OS, and allocator tuning for a
//! service process.

use std::io;
#[cfg(target_os = "macos")]
use std::mem::{offset_of, size_of};
use std::path::PathBuf;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::time::Duration;
use std::time::SystemTime;

/// Wall-clock start of this boot, for distinguishing stale sockets left by an OS restart.
#[cfg(target_os = "macos")]
pub(crate) fn boot_time() -> Option<SystemTime> {
    let mut mib = [libc::CTL_KERN, libc::KERN_BOOTTIME];
    let mut bytes = [0; size_of::<libc::timeval>()];
    if read_sysctl(&mut mib, &mut bytes)? != bytes.len() {
        return None;
    }
    let start = offset_of!(libc::timeval, tv_sec);
    let end = start + size_of::<libc::time_t>();
    let secs = libc::time_t::from_ne_bytes(bytes[start..end].try_into().ok()?);
    std::time::UNIX_EPOCH.checked_add(Duration::from_secs(secs.try_into().ok()?))
}

#[cfg(target_os = "linux")]
pub(crate) fn boot_time() -> Option<SystemTime> {
    let uptime = rustix::system::sysinfo().uptime.try_into().ok()?;
    SystemTime::now().checked_sub(Duration::from_secs(uptime))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn boot_time() -> Option<SystemTime> {
    None
}

#[cfg(target_os = "macos")]
fn process_info<const N: usize>(pid: u32, flavor: libc::c_int) -> Option<[u8; N]> {
    #[repr(align(8))]
    struct Buffer<const N: usize>([u8; N]);

    let pid = libc::c_int::try_from(pid).ok()?;
    let size = libc::c_int::try_from(N).ok()?;
    let mut bytes = Buffer([0; N]);
    // SAFETY: the buffer is aligned for the two process records, writable for size bytes,
    // and lives through the call. proc_pidinfo writes at most that size.
    let written = unsafe { libc::proc_pidinfo(pid, flavor, 0, bytes.0.as_mut_ptr().cast(), size) };
    (written == size).then_some(bytes.0)
}

#[cfg(target_os = "macos")]
fn name(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes.split(|&byte| byte == 0).next()?).ok()?;
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(target_os = "macos")]
pub(crate) fn cwd(pid: u32) -> Option<String> {
    let info = process_info::<{ size_of::<libc::proc_vnodepathinfo>() }>(
        pid,
        libc::PROC_PIDVNODEPATHINFO,
    )?;
    let start = offset_of!(libc::proc_vnodepathinfo, pvi_cdir)
        + offset_of!(libc::vnode_info_path, vip_path);
    name(&info[start..offset_of!(libc::proc_vnodepathinfo, pvi_rdir)])
}

#[cfg(target_os = "linux")]
pub(crate) fn cwd(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/cwd"))
        .ok()
        .map(|path| path.to_string_lossy().into_owned())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn cwd(_pid: u32) -> Option<String> {
    None
}

/// OS start identity for comparing two observations of a live PID on this boot.
/// A wall-clock age rounded to seconds cannot distinguish rapid PID reuse.
#[cfg(target_os = "macos")]
pub(crate) fn start_identity(pid: u32) -> Option<(u64, u64)> {
    let info = process_info::<{ size_of::<libc::proc_bsdinfo>() }>(pid, libc::PROC_PIDTBSDINFO)?;
    let word = |offset: usize| {
        Some(u64::from_ne_bytes(
            info.get(offset..offset + 8)?.try_into().ok()?,
        ))
    };
    Some((
        word(offset_of!(libc::proc_bsdinfo, pbi_start_tvsec))?,
        word(offset_of!(libc::proc_bsdinfo, pbi_start_tvusec))?,
    ))
}

#[cfg(target_os = "linux")]
pub(crate) fn start_identity(pid: u32) -> Option<(u64, u64)> {
    // The second field (comm) may itself contain spaces and closing parentheses.
    let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    let rest = stat.rsplit(|b| *b == b')').next()?;
    let ticks = std::str::from_utf8(rest)
        .ok()?
        .split_ascii_whitespace()
        .nth(19)?
        .parse()
        .ok()?;
    Some((ticks, 0))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn start_identity(_pid: u32) -> Option<(u64, u64)> {
    None
}

#[cfg(target_os = "macos")]
pub(crate) fn foreground_executable(pid: u32, group: u32) -> Option<String> {
    let info = process_info::<{ size_of::<libc::proc_bsdinfo>() }>(pid, libc::PROC_PIDTBSDINFO)?;
    let offset = offset_of!(libc::proc_bsdinfo, pbi_pgid);
    let result_group = u32::from_ne_bytes(info[offset..offset + 4].try_into().ok()?);
    if result_group != group {
        return None;
    }
    let start = offset_of!(libc::proc_bsdinfo, pbi_name);
    let end = offset_of!(libc::proc_bsdinfo, pbi_nfiles);
    let short = &info[start..end];
    if short.iter().take_while(|&&byte| byte != 0).count() >= short.len() - 1
        && let Some(executable) = full_executable_name(pid)
    {
        return Some(executable);
    }
    name(short).or_else(|| {
        let start = offset_of!(libc::proc_bsdinfo, pbi_comm);
        name(&info[start..offset_of!(libc::proc_bsdinfo, pbi_name)])
    })
}

#[cfg(target_os = "macos")]
pub(crate) fn full_executable_name(pid: u32) -> Option<String> {
    executable_path(pid)?
        .file_name()?
        .to_str()
        .map(str::to_owned)
}

#[cfg(target_os = "macos")]
pub(crate) fn executable_path(pid: u32) -> Option<std::path::PathBuf> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: path is writable for the advertised length and lives through the call.
    let written = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    if written <= 0 {
        return None;
    }
    let path = std::ffi::CStr::from_bytes_until_nul(&path)
        .ok()?
        .to_str()
        .ok()?;
    Some(std::path::PathBuf::from(path))
}

#[cfg(target_os = "linux")]
pub(crate) fn foreground_executable(pid: u32, group: u32) -> Option<String> {
    // The command in parentheses may contain spaces or parentheses. State, parent PID and
    // process group are the first three fields after its final delimiter.
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, fields) = stat.rsplit_once(") ")?;
    let result_group = fields.split_whitespace().nth(2)?.parse::<u32>().ok()?;
    if result_group != group {
        return None;
    }
    let executable = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    let name = executable.file_name()?.to_string_lossy();
    Some(name.strip_suffix(" (deleted)").unwrap_or(&name).to_owned())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn foreground_executable(_pid: u32, _group: u32) -> Option<String> {
    None
}

/// The most bytes of one process's argument and environment area read.
const MAX_ENVIRON_BYTES: usize = 4 << 20;

/// The values of `names` in the environment `pid` was started with (later changes inside the
/// process are not seen), read from the system with no process started. macOS shows an empty
/// environment for its own platform programs (those under /bin, /usr/bin), so for those no name is
/// found. Only the named variables
/// are kept; everything else is dropped as it is read. `None` when the process is gone or the
/// system refuses the read (another user's process, or a protected one).
pub(crate) fn environment(pid: u32, names: &[&str]) -> Option<Vec<(String, String)>> {
    let raw = environ_bytes(pid)?;
    let entries = environ_entries(&raw)?;
    Some(pick_env(entries, names))
}

/// The named `NAME=value` entries, the first of each name (as `getenv` answers), in `names` order.
fn pick_env<'a>(entries: impl Iterator<Item = &'a [u8]>, names: &[&str]) -> Vec<(String, String)> {
    let mut found: Vec<Option<String>> = vec![None; names.len()];
    for entry in entries {
        let Some(eq) = entry.iter().position(|&b| b == b'=') else {
            continue;
        };
        let Ok(name) = std::str::from_utf8(&entry[..eq]) else {
            continue;
        };
        if let Some(i) = names.iter().position(|n| *n == name)
            && found[i].is_none()
            && let Ok(value) = std::str::from_utf8(&entry[eq + 1..])
        {
            found[i] = Some(value.to_owned());
        }
    }
    names
        .iter()
        .zip(found)
        .filter_map(|(n, v)| Some(((*n).to_owned(), v?)))
        .collect()
}

#[cfg(target_os = "linux")]
fn environ_bytes(pid: u32) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    std::fs::File::open(format!("/proc/{pid}/environ"))
        .ok()?
        .take(MAX_ENVIRON_BYTES as u64)
        .read_to_end(&mut out)
        .ok()?;
    Some(out)
}

/// `/proc/<pid>/environ`: NUL-separated entries.
#[cfg(target_os = "linux")]
fn environ_entries(raw: &[u8]) -> Option<impl Iterator<Item = &[u8]>> {
    Some(raw.split(|&b| b == 0).filter(|e| !e.is_empty()))
}

#[cfg(target_os = "macos")]
fn environ_bytes(pid: u32) -> Option<Vec<u8>> {
    let pid = libc::c_int::try_from(pid).ok()?;
    // The kernel wants a buffer of the system's argument area size (ARG_MAX) exactly.
    let argmax = nix::unistd::sysconf(nix::unistd::SysconfVar::ARG_MAX)
        .ok()
        .flatten()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| (1..=MAX_ENVIRON_BYTES).contains(n))?;
    let mut buf = vec![0u8; argmax];
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let size = read_sysctl(&mut mib, &mut buf)?;
    buf.truncate(size);
    Some(buf)
}

#[cfg(target_os = "macos")]
fn read_sysctl(mib: &mut [libc::c_int], buf: &mut [u8]) -> Option<usize> {
    let names = mib.len().try_into().ok()?;
    let mut size = buf.len();
    // SAFETY: mib and buf are valid for the lengths passed. The kernel writes at most size
    // bytes into buf and stores the number written in size. No new value is set (null, 0).
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            names,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (rc == 0 && size <= buf.len()).then_some(size)
}

/// `KERN_PROCARGS2`: the argument count (a native `int`), the executable path, NUL padding, the
/// arguments, then the environment entries up to the first empty one.
#[cfg(any(target_os = "macos", test))]
type ProcArgs<'a> = (Vec<&'a [u8]>, Vec<&'a [u8]>);

#[cfg(any(target_os = "macos", test))]
fn procargs(raw: &[u8]) -> Option<ProcArgs<'_>> {
    const INT: usize = 4;
    let argc = usize::try_from(i32::from_ne_bytes(raw.get(..INT)?.try_into().ok()?)).ok()?;
    let rest = &raw[INT..];
    let path_end = rest.iter().position(|&b| b == 0)?;
    let mut at = path_end;
    while rest.get(at) == Some(&0) {
        at += 1;
    }
    let mut fields = rest[at..].split(|&b| b == 0);
    let mut args = Vec::new();
    for _ in 0..argc {
        args.push(fields.next()?);
    }
    Some((args, fields.take_while(|e| !e.is_empty()).collect()))
}

#[cfg(any(target_os = "macos", test))]
fn procargs_env(raw: &[u8]) -> Option<impl Iterator<Item = &[u8]>> {
    procargs(raw).map(|(_, env)| env.into_iter())
}

#[cfg(target_os = "macos")]
fn environ_entries(raw: &[u8]) -> Option<impl Iterator<Item = &[u8]>> {
    procargs_env(raw)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn environ_bytes(_pid: u32) -> Option<Vec<u8>> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn environ_entries(_raw: &[u8]) -> Option<std::iter::Empty<&[u8]>> {
    None
}

/// The arguments `pid` was started with, program first, each as the process received it (a command
/// line joined by `ps` cannot be split back). Untrusted text that may hold credentials. `None`
/// when the process is gone or the system refuses the read.
#[cfg(target_os = "linux")]
pub(crate) fn argv(pid: u32) -> Option<Vec<String>> {
    use std::io::Read;
    let mut raw = Vec::new();
    std::fs::File::open(format!("/proc/{pid}/cmdline"))
        .ok()?
        .take(MAX_ENVIRON_BYTES as u64)
        .read_to_end(&mut raw)
        .ok()?;
    let raw = raw.strip_suffix(&[0]).unwrap_or(&raw);
    (!raw.is_empty()).then(|| {
        raw.split(|&b| b == 0)
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect()
    })
}

#[cfg(target_os = "macos")]
pub(crate) fn argv(pid: u32) -> Option<Vec<String>> {
    let raw = environ_bytes(pid)?;
    let (args, _) = procargs(&raw)?;
    Some(
        args.iter()
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect(),
    )
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn argv(_pid: u32) -> Option<Vec<String>> {
    None
}

/// Effective owner from the kernel's public process metadata. This can succeed even
/// when the fuller process record or arguments are restricted to that user.
#[cfg(target_os = "macos")]
pub(crate) fn owner_uid(pid: u32) -> Option<u32> {
    let info = process_info::<{ size_of::<libc::proc_bsdshortinfo>() }>(
        pid,
        libc::PROC_PIDT_SHORTBSDINFO,
    )?;
    let offset = offset_of!(libc::proc_bsdshortinfo, pbsi_uid);
    Some(u32::from_ne_bytes(
        info[offset..offset + 4].try_into().ok()?,
    ))
}

#[cfg(target_os = "linux")]
pub(crate) fn owner_uid(pid: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))?
        .split_ascii_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn owner_uid(_: u32) -> Option<u32> {
    None
}

/// The kernel's current parent PID.
#[cfg(target_os = "macos")]
pub(crate) fn parent(pid: u32) -> Option<u32> {
    let info = process_info::<{ size_of::<libc::proc_bsdinfo>() }>(pid, libc::PROC_PIDTBSDINFO)?;
    let offset = offset_of!(libc::proc_bsdinfo, pbi_ppid);
    Some(u32::from_ne_bytes(
        info[offset..offset + 4].try_into().ok()?,
    ))
}

#[cfg(target_os = "linux")]
pub(crate) fn parent(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(") ")?
        .1
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn parent(_: u32) -> Option<u32> {
    None
}

#[cfg(target_os = "macos")]
pub(crate) use full_executable_name as executable_name;

#[cfg(target_os = "linux")]
pub(crate) fn executable_name(pid: u32) -> Option<String> {
    let path = executable_path(pid)?;
    let name = path.file_name()?.to_str()?;
    Some(name.strip_suffix(" (deleted)").unwrap_or(name).to_owned())
}

#[cfg(target_os = "linux")]
pub(crate) fn executable_path(pid: u32) -> Option<std::path::PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn executable_name(_: u32) -> Option<String> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn executable_path(_: u32) -> Option<std::path::PathBuf> {
    None
}

/// The session id of `pid` (no process started). `Ok(None)` when the session's leader is outside
/// this PID namespace: the kernel reports 0, which names no session here and must never be taken
/// for a match. `Err` when the process is gone or cannot be asked.
///
/// These three use `nix` because the `rustix` wrappers assume the result is never 0: they panic
/// in a debug build and are undefined behaviour in a release build.
pub(crate) fn session_id(pid: i32) -> io::Result<Option<i32>> {
    Ok(known_id(nix::unistd::getsid(Some(positive(pid)?))?))
}

/// The process group of `pid`; see [`session_id`].
pub(crate) fn group_id(pid: i32) -> io::Result<Option<i32>> {
    Ok(known_id(nix::unistd::getpgid(Some(positive(pid)?))?))
}

/// The process group of this process; see [`session_id`].
pub(crate) fn own_group_id() -> Option<i32> {
    known_id(nix::unistd::getpgrp())
}

/// The system reads pid 0 as "the caller", which is never what a lookup by pid means.
fn positive(pid: i32) -> io::Result<nix::unistd::Pid> {
    (pid > 0)
        .then(|| nix::unistd::Pid::from_raw(pid))
        .ok_or_else(|| io::ErrorKind::InvalidInput.into())
}

fn known_id(id: nix::unistd::Pid) -> Option<i32> {
    Some(id.as_raw()).filter(|id| *id > 0)
}

/// The terminal-session id of `pid`, from the system. `None` for a process that is gone or cannot
/// be asked, and for a session that cannot be named here.
pub(crate) fn session_of(pid: i32) -> Option<i32> {
    session_id(pid).ok().flatten()
}

/// Every process id this one can see, or `None` when the process table cannot be read here.
/// From one bounded `ps` run (no foreign call).
#[cfg(target_os = "macos")]
pub(crate) fn pids() -> Option<Vec<i32>> {
    const CAP: usize = 4 << 20;
    let ps = if std::path::Path::new("/bin/ps").exists() {
        "/bin/ps"
    } else {
        "ps"
    };
    let ran = crate::childenv::run_bounded(
        &[ps, "-A", "-o", "pid="],
        None,
        // Run by the supervisor: a slow table read must not hold up its other work long.
        std::time::Duration::from_secs(1),
        CAP,
    )?;
    if ran.timed_out || ran.code != Some(0) || ran.out.len() >= CAP {
        return None;
    }
    Some(
        ran.out
            .split_whitespace()
            .filter_map(|pid| pid.parse().ok())
            .collect(),
    )
}

/// Every process id this one can see, or `None` when the process table cannot be read here.
#[cfg(target_os = "linux")]
pub(crate) fn pids() -> Option<Vec<i32>> {
    Some(
        std::fs::read_dir("/proc")
            .ok()?
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
            .collect(),
    )
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn pids() -> Option<Vec<i32>> {
    None
}

/// Absolute path of the command-line client: `SEYAL_CLI` when the daemon was started with one,
/// else a `seyalctl` next to this program. A daemon started from inside a pane inherited that
/// pane's `SEYAL_CLI`, which may belong to another install, so its own `seyalctl` comes first.
pub(crate) fn cli_path() -> Option<String> {
    let given = std::env::var_os("SEYAL_CLI").map(PathBuf::from);
    let exe = std::env::current_exe().ok();
    let bundled = exe.as_ref().is_some_and(|path| {
        path.ends_with("Contents/MacOS/seyal-term")
            || path.ends_with("Contents/MacOS/seyal-term-service")
    });
    let sibling = exe.and_then(|exe| {
        let dir = exe.parent()?;
        // Test and bench binaries live one level down (`deps/`).
        [Some(dir), dir.parent()]
            .into_iter()
            .flatten()
            .map(|d| d.join("seyalctl"))
            .find(|p| p.is_file())
    });
    let from_pane = std::env::var_os("SEYAL_SESSION").is_some();
    // Another app's client talks to that app's service: never hand it to our panes.
    let given = given.filter(|_| !seyal_client::channel::in_foreign_pane());
    choose_cli(given, sibling, from_pane || bundled)
}

fn choose_cli(given: Option<PathBuf>, sibling: Option<PathBuf>, from_pane: bool) -> Option<String> {
    let given = given.filter(|p| p.is_absolute() && p.is_file());
    let chosen = if from_pane {
        sibling.or(given)
    } else {
        given.or(sibling)
    };
    chosen.and_then(|p| p.to_str().map(String::from))
}

/// Malloc arenas a service process keeps on Linux with glibc (see [`limit_allocator_arenas`]).
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub const SERVICE_MALLOC_ARENAS: i32 = 4;

/// Caps glibc's malloc arenas for a service process. Call it first in the service's `main`,
/// before anything starts a thread: it does nothing unless the process has exactly one thread.
///
/// glibc gives each allocating thread its own arena, up to eight per core, and keeps memory freed
/// in an arena for that arena. The service runs one thread per connection (up to 128), so the
/// memory of replies already sent stays resident: 128 slow clients asking for `actions.list` grew
/// the process by about 630 MiB on a 15-core Linux host, against about 80 to 130 MiB with a few
/// arenas (macOS, which keeps no per-thread arenas, about 100 MiB; `docs/limits.md`). glibc fixes
/// its arena limit for good once more than eight threads have allocated, so a later call would
/// change nothing. An arena limit set by the user (`MALLOC_ARENA_MAX`, or `glibc.malloc.arena_max`
/// in `GLIBC_TUNABLES`) wins. Elsewhere (macOS, musl) this does nothing.
pub fn limit_allocator_arenas() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        let one_thread = std::fs::read_to_string("/proc/self/status").is_ok_and(|s| {
            s.lines()
                .any(|l| l.split_whitespace().eq(["Threads:", "1"]))
        });
        let tuned = std::env::var_os("GLIBC_TUNABLES")
            .is_some_and(|t| t.to_string_lossy().contains("glibc.malloc.arena_max"));
        if one_thread && std::env::var_os("MALLOC_ARENA_MAX").is_none() && !tuned {
            // SAFETY: `mallopt` is MT-unsafe, and this process has one thread (checked just above;
            // only this thread could start another), so nothing allocates during the call. A
            // refusal (0) leaves glibc's default, which is still correct.
            unsafe { libc::mallopt(libc::M_ARENA_MAX, SERVICE_MALLOC_ARENAS) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn process_start_identity_is_stable_and_not_an_elapsed_age() {
        let pid = std::process::id();
        let identity = start_identity(pid).unwrap();
        assert!(identity.0 > 0);
        assert_eq!(start_identity(pid), Some(identity));
        assert!(start_identity(u32::MAX).is_none());
    }

    #[test]
    fn a_daemon_started_from_a_pane_prefers_its_own_client() {
        let me = std::env::current_exe().unwrap();
        let other = PathBuf::from("/bin/sh");
        let given = Some(other.clone());
        let own = Some(me.clone());
        let text = |p: &PathBuf| p.to_str().map(String::from);
        assert_eq!(choose_cli(given.clone(), own.clone(), false), text(&other));
        assert_eq!(choose_cli(given.clone(), own, true), text(&me));
        assert_eq!(choose_cli(given, None, true), text(&other));
        assert_eq!(choose_cli(Some("relative".into()), None, false), None);
    }

    #[test]
    fn procargs_layout_yields_only_the_environment() {
        let mut raw = 2i32.to_ne_bytes().to_vec();
        raw.extend_from_slice(
            b"/bin/kubectl\0\0\0\0kubectl\0get\0A=1\0KUBECONFIG=/x:/y\0\0junk=2\0",
        );
        let env: Vec<&[u8]> = procargs_env(&raw).unwrap().collect();
        assert_eq!(env, [&b"A=1"[..], b"KUBECONFIG=/x:/y"]);
        assert!(
            procargs_env(&raw[..2]).is_none(),
            "a short record is refused"
        );
        let mut lying = 9i32.to_ne_bytes().to_vec();
        lying.extend_from_slice(b"/p\0a\0");
        assert!(
            procargs_env(&lying).is_none(),
            "more arguments than present"
        );
    }

    #[test]
    fn only_named_variables_are_kept_first_one_wins() {
        let entries = [
            &b"SECRET=x"[..],
            b"KUBECONFIG=/a",
            b"KUBECONFIG=/b",
            b"noeq",
            b"HOME=/h",
        ];
        assert_eq!(
            pick_env(entries.into_iter(), &["HOME", "KUBECONFIG", "MISSING"]),
            [
                ("HOME".to_owned(), "/h".to_owned()),
                ("KUBECONFIG".to_owned(), "/a".to_owned())
            ]
        );
    }

    /// Started by the test below as its probe process (run alone, it returns at once).
    #[test]
    #[ignore = "helper process for reads_a_child_processes_start_environment"]
    fn env_probe_sleeper() {
        if std::env::var_os("SEYAL_ENV_PROBE").is_some() {
            std::thread::sleep(std::time::Duration::from_secs(5));
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn reads_a_child_processes_start_environment() {
        // The test program itself, not a system one: macOS does not show the environment of its
        // own platform programs (`/bin/sleep`), while it does for programs such as kubectl.
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "platform::process::tests::env_probe_sleeper",
            ])
            .env("SEYAL_ENV_PROBE", "probe-value")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut got = None;
        for _ in 0..100 {
            got = environment(child.id(), &["SEYAL_ENV_PROBE"]);
            if got.as_ref().is_some_and(|v| !v.is_empty()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(
            got.unwrap(),
            [("SEYAL_ENV_PROBE".to_owned(), "probe-value".to_owned())]
        );
        assert!(environment(u32::MAX >> 1, &["HOME"]).is_none());
    }
}

#[cfg(test)]
mod id_tests {
    use super::*;

    #[test]
    fn a_zero_id_is_unknown() {
        assert_eq!(known_id(nix::unistd::Pid::from_raw(0)), None);
        assert_eq!(known_id(nix::unistd::Pid::from_raw(7)), Some(7));
        // Never the system's "the caller".
        assert!(session_id(0).is_err() && group_id(0).is_err());
    }
}
