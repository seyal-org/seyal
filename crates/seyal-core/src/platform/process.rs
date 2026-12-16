//! Process identity and working directories supplied by the OS.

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

/// The name the foreground group leader was started under, as `ps` reports it: for a program run
/// through a symlink (`~/.local/bin/claude -> .../versions/1.2.3`) that is the link's name, not the
/// file it points at. Agent detection matches on this; [`foreground_executable`] is the fallback.
#[cfg(target_os = "macos")]
pub(crate) fn foreground_invoked_name(pid: u32, group: u32) -> Option<String> {
    let info = process_info::<{ size_of::<libc::proc_bsdinfo>() }>(pid, libc::PROC_PIDTBSDINFO)?;
    let offset = offset_of!(libc::proc_bsdinfo, pbi_pgid);
    if u32::from_ne_bytes(info[offset..offset + 4].try_into().ok()?) != group {
        return None;
    }
    // KERN_PROCARGS2: argc (4 bytes), then the path the program was executed by, NUL-terminated.
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, libc::c_int::try_from(pid).ok()?];
    let mut buffer = vec![0u8; 256 * 1024];
    let mut size: libc::size_t = buffer.len();
    // SAFETY: mib has three entries as declared; buffer is writable for `size` bytes and lives
    // through the call; sysctl writes at most `size` bytes and updates it.
    let status = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if status != 0 || size <= 4 {
        return foreground_executable(pid, group);
    }
    let path = std::str::from_utf8(buffer[4..size].split(|&byte| byte == 0).next()?).ok()?;
    let invoked = path.rsplit('/').next().filter(|name| !name.is_empty())?;
    Some(invoked.to_owned())
}

#[cfg(target_os = "linux")]
pub(crate) fn foreground_invoked_name(pid: u32, group: u32) -> Option<String> {
    // `comm` is the name the program runs under (the one `ps` shows); a program that renames
    // itself, or runs through a link, keeps that name where `exe` points at the real file.
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, fields) = stat.rsplit_once(") ")?;
    if fields.split_whitespace().nth(2)?.parse::<u32>().ok()? != group {
        return None;
    }
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let comm = comm.trim_end_matches('\n');
    (!comm.is_empty()).then(|| comm.to_owned())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn foreground_invoked_name(_pid: u32, _group: u32) -> Option<String> {
    None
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
