//! Process identity and working directories supplied by the OS, and allocator tuning for a
//! service process.

#[cfg(target_os = "macos")]
use std::mem::{offset_of, size_of};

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
fn full_executable_name(pid: u32) -> Option<String> {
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
    std::path::Path::new(path)
        .file_name()?
        .to_str()
        .map(str::to_owned)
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

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn session_of(pid: i32) -> Option<i32> {
    let pid = rustix::process::Pid::from_raw(pid)?;
    Some(
        rustix::process::getsid(Some(pid))
            .ok()?
            .as_raw_nonzero()
            .get(),
    )
}

/// The terminal-session ids of every process this one can see, or `None` when the process
/// table cannot be read here. The pids come from one bounded `ps` run (no foreign call); each
/// pid's session is then asked of the system.
#[cfg(target_os = "macos")]
pub(crate) fn session_ids() -> Option<std::collections::HashSet<i32>> {
    const CAP: usize = 4 << 20;
    let ps = if std::path::Path::new("/bin/ps").exists() {
        "/bin/ps"
    } else {
        "ps"
    };
    let ran = crate::childenv::run_bounded(
        &[ps, "-A", "-o", "pid="],
        None,
        std::time::Duration::from_secs(5),
        CAP,
    )?;
    if ran.timed_out || ran.code != Some(0) || ran.out.len() >= CAP {
        return None;
    }
    Some(
        ran.out
            .split_whitespace()
            .filter_map(|pid| pid.parse::<i32>().ok())
            .filter_map(session_of)
            .collect(),
    )
}

/// The terminal-session ids of every process this one can see, or `None` when the process
/// table cannot be read here.
#[cfg(target_os = "linux")]
pub(crate) fn session_ids() -> Option<std::collections::HashSet<i32>> {
    Some(
        std::fs::read_dir("/proc")
            .ok()?
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<i32>().ok())
            .filter_map(session_of)
            .collect(),
    )
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn session_ids() -> Option<std::collections::HashSet<i32>> {
    None
}

/// Absolute path of the command-line client: `SEYAL_CLI` when the daemon was started with one
/// (the app that embeds the runtime sets it), else a `seyalctl` next to this program.
pub(crate) fn cli_path() -> Option<String> {
    let given = std::env::var_os("SEYAL_CLI").map(std::path::PathBuf::from);
    if let Some(p) = given.filter(|p| p.is_absolute() && p.is_file()) {
        return p.to_str().map(String::from);
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    // Test and bench binaries live one level down (`deps/`).
    [Some(dir), dir.parent()]
        .into_iter()
        .flatten()
        .map(|d| d.join("seyalctl"))
        .find(|p| p.is_file())
        .and_then(|p| p.to_str().map(String::from))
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
