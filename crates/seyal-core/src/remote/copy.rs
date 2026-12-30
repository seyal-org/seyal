//! Resumable, verified file copy (REMOTE-023). Data goes to a channel-specific partial file beside the target; on retry the
//! existing partial is checked against the source prefix hash and continued from that offset
//! (or restarted when it does not match). The final bytes are hashed on both sides and the
//! partial is renamed into place atomically. An existing target is never replaced unless asked.

use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    time::Duration,
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::remote::quote as shell_quote;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::remote::ssh::{R, SHA_CMD, Transport, ok};

const CHUNK: usize = 4 * 1024 * 1024;
/// Largest file one copy handles.
pub const MAX_FILE: u64 = 4 * 1024 * 1024 * 1024;
pub const PART: &str = seyal_client::channel::TRANSFER_PART_SUFFIX;

/// Remote targets are constrained: absolute, no `..`, no control characters.
pub fn check_remote_path(p: &str) -> R<()> {
    if !(p.starts_with('/') || p.starts_with("~/"))
        || p.len() > 1024
        || p.ends_with('/')
        || p.chars().any(|c| c.is_control())
        || p.split('/').any(|c| c == "..")
    {
        return Err("remote path must be absolute, without .. or control characters".into());
    }
    Ok(())
}

/// A remote path as one shell word. A leading `~/` is the remote user's home, which only the
/// remote shell knows, so it is left to `$HOME` there instead of a command asking for it.
fn quote(path: &str) -> String {
    match path.strip_prefix("~/") {
        Some(rest) => format!("\"$HOME\"/{}", shell_quote(rest)),
        None => shell_quote(path),
    }
}

/// sha256 of the first `len` bytes of `f` (all if `None`), plus the count hashed.
fn hash_prefix(f: &mut File, len: Option<u64>) -> std::io::Result<(String, u64)> {
    f.seek(SeekFrom::Start(0))?;
    let mut h = Sha256::new();
    let mut left = len.unwrap_or(u64::MAX);
    let mut n = 0;
    let mut buf = vec![0u8; 256 * 1024];
    while left > 0 {
        let want = buf.len().min(left.min(usize::MAX as u64) as usize);
        let r = f.read(&mut buf[..want])?;
        if r == 0 {
            break;
        }
        h.update(&buf[..r]);
        left -= r as u64;
        n += r as u64;
    }
    Ok((crate::work::hex(&h.finalize()), n))
}

fn remote_size(t: &dyn Transport, path: &str, to: Duration) -> R<Option<u64>> {
    // census: host.copy_to, host.copy_from
    let o = t.run(
        &format!(
            "if [ -f {p} ]; then wc -c < {p}; else echo -; fi",
            p = quote(path)
        ),
        None,
        to,
    )?;
    let o = ok(o, "stat")?;
    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
    if s == "-" {
        return Ok(None);
    }
    s.parse()
        .map(Some)
        .map_err(|_| format!("unexpected size {s:?}"))
}

fn remote_hash(t: &dyn Transport, path: &str, prefix: Option<u64>, to: Duration) -> R<String> {
    let src = match prefix {
        Some(n) => format!("head -c {n} {}", quote(path)),
        None => format!("cat {}", quote(path)),
    };
    // census: host.copy_to, host.copy_from
    let o = ok(t.run(&format!("{src} | {SHA_CMD}"), None, to)?, "hash")?;
    let h = String::from_utf8_lossy(&o.stdout).trim().to_string();
    if h.len() != 64 {
        return Err("remote has no sha256 tool".into());
    }
    Ok(h)
}

pub struct Opts<'a> {
    pub overwrite: bool,
    /// Largest file one transfer may move (the `remote.transfer_max_bytes` setting); a larger one
    /// is refused before any byte moves.
    pub limit: u64,
    /// Set by `host.copy_cancel`: the transfer stops after the chunk in flight and stays resumable.
    pub cancel: Option<&'a AtomicBool>,
    /// Told `(bytes so far, total)` after each chunk.
    pub progress: Option<&'a (dyn Fn(u64, u64) + Sync)>,
    /// Stop after sending this many bytes in this call (the transfer stays resumable). Lets a
    /// caller bound one call; also how interruption is exercised in tests.
    pub max_bytes: Option<u64>,
    pub timeout: Duration,
}

impl Opts<'_> {
    fn cancelled(&self) -> bool {
        self.cancel.is_some_and(|c| c.load(Ordering::SeqCst))
    }
    fn report(&self, done: u64, total: u64) {
        if let Some(p) = self.progress {
            p(done, total);
        }
    }
}

fn too_large(size: u64, limit: u64) -> String {
    let limit = limit.min(MAX_FILE);
    format!(
        "too_large: the file is {size} bytes and a transfer may move at most {limit} (remote.transfer_max_bytes)"
    )
}

/// local -> remote.
pub fn upload(t: &dyn Transport, local: &Path, remote: &str, o: &Opts) -> R<Value> {
    let f = File::open(local).map_err(|e| format!("open {}: {e}", local.display()))?;
    upload_file(t, f, remote, o)
}

/// local -> remote, from a file the caller already opened (inside an authorized root).
pub fn upload_file(t: &dyn Transport, mut f: File, remote: &str, o: &Opts) -> R<Value> {
    check_remote_path(remote)?;
    let meta = f.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("source is not a regular file".into());
    }
    let size = meta.len();
    if size > o.limit.min(MAX_FILE) {
        return Err(too_large(size, o.limit));
    }
    let part = format!("{remote}{PART}");
    // What sits at the target: a folder is always refused, anything else unless `overwrite`.
    // It is asked again right before the rename, since the host may change while bytes are sent.
    let check_target = || -> R<()> {
        // census: host.copy_to
        let o_ = t.run(
            &format!(
                "if [ -d {p} ]; then echo dir; elif [ -e {p} ] || [ -L {p} ]; then echo other; else echo none; fi",
                p = quote(remote)
            ),
            None,
            o.timeout,
        )?;
        let o_ = ok(o_, "stat")?;
        match String::from_utf8_lossy(&o_.stdout).trim() {
            "dir" => Err(format!("{remote} is a folder; give the file's full path")),
            "other" if !o.overwrite => Err(format!(
                "{remote} exists; pass overwrite:true to replace it"
            )),
            "other" | "none" => Ok(()),
            s => Err(format!("unexpected kind {s:?}")),
        }
    };
    check_target()?;
    // Resume point: the partial's length, if its bytes match our prefix.
    let mut offset = match remote_size(t, &part, o.timeout)? {
        Some(n) if n <= size => {
            let (want, _) = hash_prefix(&mut f, Some(n)).map_err(|e| e.to_string())?;
            if n == 0 || remote_hash(t, &part, Some(n), o.timeout)? == want {
                n
            } else {
                0
            }
        }
        _ => 0,
    };
    let resumed_from = offset;
    if offset == 0 {
        // census: host.copy_to
        ok(
            t.run(&format!(": > {}", quote(&part)), None, o.timeout)?,
            "create",
        )?;
    }
    let budget = o.max_bytes.unwrap_or(u64::MAX);
    let mut sent = 0u64;
    f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; CHUNK];
    while offset < size && sent < budget && !o.cancelled() {
        let want = (CHUNK as u64).min(size - offset).min(budget - sent) as usize;
        f.read_exact(&mut buf[..want]).map_err(|e| e.to_string())?;
        // census: host.copy_to
        ok(
            t.run(
                &format!("cat >> {}", quote(&part)),
                Some(&buf[..want]),
                o.timeout,
            )?,
            "append",
        )?;
        offset += want as u64;
        sent += want as u64;
        o.report(offset, size);
    }
    if offset < size {
        return Ok(
            json!({"complete": false, "cancelled": o.cancelled(), "bytes": offset, "total": size,
            "resumed_from": resumed_from, "partial": part, "verified": false}),
        );
    }
    let (want, n) = hash_prefix(&mut f, None).map_err(|e| e.to_string())?;
    if n != size || remote_size(t, &part, o.timeout)? != Some(size) {
        return Err(
            "size mismatch after transfer; partial kept, retry to resume or restart".into(),
        );
    }
    if remote_hash(t, &part, None, o.timeout)? != want {
        // Corrupt: drop the partial so the retry restarts from zero.
        // census: host.copy_to
        let _ = t.run(&format!("rm -f {}", quote(&part)), None, o.timeout);
        return Err("checksum mismatch; partial discarded".into());
    }
    // The host may have changed while the bytes were sent: look again right before the rename.
    check_target()?;
    // census: host.copy_to
    ok(
        t.run(
            &format!("mv -f {} {}", quote(&part), quote(remote)),
            None,
            o.timeout,
        )?,
        "rename",
    )?;
    Ok(
        json!({"complete": true, "bytes": size, "total": size, "resumed_from": resumed_from,
        "sha256": want, "verified": true}),
    )
}

/// remote -> local.
pub fn download(t: &dyn Transport, remote: &str, local: &Path, o: &Opts) -> R<Value> {
    let part = part_path(local);
    let f = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .truncate(false)
        .open(&part)
        .map_err(|e| format!("open {}: {e}", part.display()))?;
    download_with(t, remote, local, f, o, &|a, b| std::fs::rename(a, b))
}

/// The partial file a download of `local` resumes into.
pub fn part_path(local: &Path) -> std::path::PathBuf {
    let mut part_name = local.as_os_str().to_owned();
    part_name.push(PART);
    std::path::PathBuf::from(part_name)
}

/// remote -> local, into a partial file the caller already opened (inside an authorized root).
pub fn download_with(
    t: &dyn Transport,
    remote: &str,
    local: &Path,
    f: File,
    o: &Opts,
    finish: &dyn Fn(&Path, &Path) -> std::io::Result<()>,
) -> R<Value> {
    let ops = DownloadOps {
        exists: &|| local.exists(),
        discard: &|| std::fs::remove_file(part_path(local)).is_ok(),
        finish,
    };
    download_with_ops(t, remote, local, f, o, &ops).map_err(|e| e.to_string())
}

pub(crate) struct DownloadOps<'a> {
    pub exists: &'a dyn Fn() -> bool,
    pub discard: &'a dyn Fn() -> bool,
    pub finish: &'a dyn Fn(&Path, &Path) -> std::io::Result<()>,
}

pub(crate) fn download_with_ops(
    t: &dyn Transport,
    remote: &str,
    local: &Path,
    mut f: File,
    o: &Opts,
    ops: &DownloadOps<'_>,
) -> std::io::Result<Value> {
    use std::io::Error;
    check_remote_path(remote).map_err(Error::other)?;
    if !o.overwrite && (ops.exists)() {
        return Err(Error::other(format!(
            "{} exists; pass overwrite:true to replace it",
            local.display()
        )));
    }
    let size = remote_size(t, remote, o.timeout)
        .map_err(Error::other)?
        .ok_or_else(|| Error::other(format!("{remote} is not a file")))?;
    if size > o.limit.min(MAX_FILE) {
        return Err(Error::other(too_large(size, o.limit)));
    }
    let part = part_path(local);
    let have = f.metadata()?.len();
    let mut offset = if have > 0 && have <= size {
        let (local_h, _) = hash_prefix(&mut f, Some(have))?;
        if remote_hash(t, remote, Some(have), o.timeout).map_err(Error::other)? == local_h {
            have
        } else {
            0
        }
    } else {
        0
    };
    if offset == 0 && have > 0 {
        f.set_len(0)?;
    }
    let resumed_from = offset;
    let budget = o.max_bytes.unwrap_or(u64::MAX);
    let mut got = 0u64;
    while offset < size && got < budget && !o.cancelled() {
        let n = (CHUNK as u64).min(size - offset).min(budget - got);
        // census: host.copy_from
        let out = ok(
            t.run(
                &format!("tail -c +{} {} | head -c {n}", offset + 1, quote(remote)),
                None,
                o.timeout,
            )
            .map_err(Error::other)?,
            "read",
        )
        .map_err(Error::other)?;
        if out.stdout.len() as u64 != n {
            return Err(Error::other("short read; retry to resume"));
        }
        f.seek(SeekFrom::End(0))?;
        f.write_all(&out.stdout)?;
        offset += n;
        got += n;
        o.report(offset, size);
    }
    if offset < size {
        return Ok(
            json!({"complete": false, "cancelled": o.cancelled(), "bytes": offset, "total": size,
            "resumed_from": resumed_from, "partial": part.display().to_string(), "verified": false}),
        );
    }
    f.flush()?;
    let (local_h, n) = hash_prefix(&mut f, None)?;
    if n != size || remote_hash(t, remote, None, o.timeout).map_err(Error::other)? != local_h {
        return Err(Error::other(if (ops.discard)() {
            "checksum mismatch; partial discarded"
        } else {
            "checksum mismatch; partial retained because cleanup was refused"
        }));
    }
    (ops.finish)(&part, local)?;
    Ok(
        json!({"complete": true, "bytes": size, "total": size, "resumed_from": resumed_from,
        "sha256": local_h, "verified": true}),
    )
}

#[cfg(test)]
mod tests {
    use super::super::ssh::LocalTransport;
    use super::*;

    fn dir(n: &str) -> std::path::PathBuf {
        let d = crate::test_support::root().join(format!("sycopy-{}-{n}", std::process::id()));
        let _ = crate::test_support::remove_own(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn opts(max: Option<u64>) -> Opts<'static> {
        Opts {
            overwrite: false,
            limit: MAX_FILE,
            cancel: None,
            progress: None,
            max_bytes: max,
            timeout: Duration::from_secs(20),
        }
    }

    #[test]
    fn paths_are_constrained() {
        for bad in ["rel", "/a/../b", "/a/", "/a\nb", ""] {
            assert!(check_remote_path(bad).is_err(), "{bad:?}");
        }
        assert!(check_remote_path("/tmp/a b/c").is_ok());
    }

    #[test]
    fn upload_onto_a_folder_is_refused_and_leaves_nothing_inside_it() {
        let d = dir("updir");
        let src = d.join("src.bin");
        std::fs::write(&src, b"data").unwrap();
        let target = d.join("folder");
        std::fs::create_dir_all(&target).unwrap();
        for overwrite in [false, true] {
            let mut o = opts(None);
            o.overwrite = overwrite;
            let e = upload(&LocalTransport, &src, target.to_str().unwrap(), &o).unwrap_err();
            assert!(e.contains("is a folder"), "{e}");
        }
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
    }

    #[test]
    fn upload_resumes_verifies_and_refuses_overwrite() {
        let d = dir("up");
        let src = d.join("src.bin");
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&src, &data).unwrap();
        let dst = d.join("it's here.bin");
        let dst_s = dst.to_str().unwrap();
        // First call is cut short, as if the link dropped.
        let r = upload(&LocalTransport, &src, dst_s, &opts(Some(100_000))).unwrap();
        assert_eq!(r["complete"], false);
        assert!(!dst.exists(), "target untouched until verified");
        // Resume continues from the verified offset.
        let r = upload(&LocalTransport, &src, dst_s, &opts(None)).unwrap();
        assert_eq!(
            (r["complete"].clone(), r["resumed_from"].clone()),
            (true.into(), 100_000.into())
        );
        assert_eq!(std::fs::read(&dst).unwrap(), data);
        assert!(!d.join(format!("it's here.bin{PART}")).exists());
        assert!(
            upload(&LocalTransport, &src, dst_s, &opts(None))
                .unwrap_err()
                .contains("exists")
        );
        // A partial with wrong bytes is not trusted: restart from 0.
        std::fs::remove_file(&dst).unwrap();
        std::fs::write(format!("{dst_s}{PART}"), b"garbage-not-a-prefix").unwrap();
        let r = upload(&LocalTransport, &src, dst_s, &opts(None)).unwrap();
        assert_eq!(r["resumed_from"], 0);
        assert_eq!(std::fs::read(&dst).unwrap(), data);
    }

    #[test]
    fn download_resumes_and_verifies() {
        let d = dir("down");
        let src = d.join("r.bin");
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 199) as u8).collect();
        std::fs::write(&src, &data).unwrap();
        let dst = d.join("l.bin");
        let r = download(
            &LocalTransport,
            src.to_str().unwrap(),
            &dst,
            &opts(Some(70_000)),
        )
        .unwrap();
        assert_eq!(r["complete"], false);
        assert!(!dst.exists());
        let r = download(&LocalTransport, src.to_str().unwrap(), &dst, &opts(None)).unwrap();
        assert_eq!(r["resumed_from"], 70_000);
        assert_eq!(r["verified"], true);
        assert_eq!(std::fs::read(&dst).unwrap(), data);
        assert!(download(&LocalTransport, src.to_str().unwrap(), &dst, &opts(None)).is_err());
    }
}
