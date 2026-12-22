//! Security tooling (SEC-007/008/010/013/015/017).
//!
//! Secrets are stored as *references* (keychain item, environment variable, owner-only file),
//! never values; `secret.job` resolves them at the moment a job starts and passes them as the
//! job's environment, only to executables the secret's grant names. Values are never logged
//! (job summaries list env names only). Isolation uses the OS's own tool and is reported as
//! unsupported when absent; it is never simulated. Measurements come from `ps` with the
//! timestamp they were taken. Updates: design and offline checksum verification only.

use crate::sync::LockExt;
use std::{path::Path, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::childenv::run_bounded;
use crate::platform::Os;
use crate::platform::clip;
use crate::redact::scrub;
use crate::runtime::str_arg;
use crate::runtime::{ActionSpec, CallResult, Runtime, err};
use crate::work::now_ms;

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "secret.set",
        description: "Register a secret reference: {name, source:{kind:'keychain',service,account,keychain?(absolute path of a keychain file; macOS)}|{kind:'env',var}|{kind:'file',path}, allow:[absolute executable path | {path, sha256?}]}; the grant binds to the resolved path (and hash if given), not the file name. The value is never stored or returned",
        scope: "approve",
        params: "{name, source, allow}",
    },
    ActionSpec {
        name: "secret.list",
        description: "Secret names, their kind and allowed executables. Never values",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "secret.remove",
        description: "Remove a secret reference",
        scope: "approve",
        params: "{name}",
    },
    ActionSpec {
        name: "secret.job",
        description: "Start a job with secrets injected as environment variables, only if the job's executable is in each secret's allow list: {argv, secrets:[{name, env}], cwd?}",
        scope: "control",
        params: "{argv, secrets, cwd?}",
    },
    ActionSpec {
        name: "isolation.capabilities",
        description: "Which OS isolation the host offers (macOS sandbox-exec, Linux unshare), probed by running it. Unsupported when absent",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "isolation.run",
        description: "Run argv as a job under isolation. os (default): writes only inside write_paths (macOS) and no network when network:false. container (needs a local docker image; nothing is pulled): read-only root, cwd mounted read-only, write_paths read-write, no network unless network:true, all capabilities dropped, no new privileges, your uid, bounded processes and memory. Refused when the mechanism is not working here; limits are listed in the result",
        scope: "control",
        params: "{argv, cwd?, write_paths?, network?, mechanism?:os|container, image?, memory_mb?, cpus?}",
    },
    ActionSpec {
        name: "resource.sessions",
        description: "CPU and resident memory of each session's process group from ps, with the sample time. %cpu is ps's own figure; processes that left the group are not counted",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "resource.host",
        description: "This host's CPU count, load average and memory from the OS, with the sample time and the source of each figure. A figure the OS does not give here is null with the reason, never estimated",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "power.report",
        description: "Daemon's own CPU use over a window (ps), its background thread cadence and what is idle. Measurement, not a guarantee",
        scope: "read",
        params: "{window_ms?}",
    },
    ActionSpec {
        name: "diagnostics.bundle",
        description: "Redacted diagnostics: versions, health, settings sources, hosts (names only), agent detection, resources. Returned inline, or written to an explicit path with confirm:true",
        scope: "admin",
        params: "{path?, confirm?}",
    },
    ActionSpec {
        name: "update.channel",
        description: "Show or set the update channel (stable|preview). Opt-in, local setting only; this daemon makes no network calls",
        scope: "admin",
        params: "{set?}",
    },
    ActionSpec {
        name: "update.check",
        description: "Release check, offline. Without a manifest: the design. With manifest (a downloaded release manifest under an authorized root), signature and allowed_signers (pinned out of band; ssh-keygen -Y format, namespace seyal-release) and optional files:[path]: whether the signature is good, the channel allowed, the version newer, each file's checksum matching, the state schema migratable, and what a restart ends. Never downloads or installs",
        scope: "read",
        params: "{manifest?, signature?, allowed_signers?, identity?, files?:[path]}",
    },
    ActionSpec {
        name: "update.verify",
        description: "Verify a downloaded file against an expected SHA-256 you supply (offline)",
        scope: "read",
        params: "{path, sha256}",
    },
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Secret {
    pub name: String,
    pub source: Value,
    /// Canonical absolute paths of the executables this secret may be given to.
    pub allow: Vec<String>,
    /// Optional SHA-256 (hex) the executable at a path must also match.
    #[serde(default)]
    pub hashes: std::collections::BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
pub struct Data {
    pub secrets: Vec<Secret>,
    pub channel: String,
}
impl Default for Data {
    fn default() -> Self {
        Data {
            secrets: vec![],
            channel: "stable".into(),
        }
    }
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| dispatch(rt, m, p))
}

/// A keychain source names a service and an account (neither empty nor option-like, since
/// `secret-tool` would read `--help` as an option) and optionally an absolute keychain file.
fn keychain_source_ok(src: &Value) -> bool {
    let name = |k: &str| {
        src[k]
            .as_str()
            .is_some_and(|s| !s.is_empty() && !s.starts_with('-'))
    };
    name("service")
        && name("account")
        && src["keychain"]
            .as_str()
            .is_none_or(|k| Path::new(k).is_absolute() && !k.starts_with('-') && !k.contains('\0'))
}

fn valid_env(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 64
        && n.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && !n.starts_with(|c: char| c.is_ascii_digit())
}

/// The command that reads a keychain item: macOS `security` (an explicit keychain file narrows the
/// search and goes last), Linux `secret-tool`. `None` on a platform with neither: the caller
/// reports `unsupported`.
fn keychain_argv<'a>(
    os: Os,
    svc: &'a str,
    acct: &'a str,
    keychain: Option<&'a str>,
) -> Option<Vec<&'a str>> {
    match os {
        Os::Macos => {
            let mut argv = vec![
                "security",
                "find-generic-password",
                "-s",
                svc,
                "-a",
                acct,
                "-w",
            ];
            if let Some(k) = keychain {
                argv.push(k);
            }
            Some(argv)
        }
        Os::Linux => Some(vec![
            "secret-tool",
            "lookup",
            "service",
            svc,
            "account",
            acct,
        ]),
        Os::Other => None,
    }
}

fn resolve(s: &Secret) -> Result<String, crate::proto::ErrorBody> {
    let src = &s.source;
    let fail = |why: &str| err("secret_unavailable", format!("{}: {why}", s.name));
    let v = match src["kind"].as_str().unwrap_or("") {
        "env" => std::env::var(src["var"].as_str().unwrap_or(""))
            .map_err(|_| fail("the variable is not set in the daemon"))?,
        "file" => {
            use std::os::unix::fs::MetadataExt;
            let p = src["path"].as_str().unwrap_or("");
            let m = std::fs::metadata(p).map_err(|_| fail("file not readable"))?;
            if !m.is_file() || m.mode() & 0o077 != 0 || m.len() > 16 * 1024 {
                return Err(fail(
                    "file must be a regular file of at most 16 KiB with no group/other access (chmod 600)",
                ));
            }
            std::fs::read_to_string(p)
                .map_err(|_| fail("file not readable"))?
                .trim_end()
                .to_string()
        }
        "keychain" => {
            let (svc, acct) = (
                src["service"].as_str().unwrap_or(""),
                src["account"].as_str().unwrap_or(""),
            );
            let Some(argv) = keychain_argv(Os::current(), svc, acct, src["keychain"].as_str())
            else {
                return Err(err(
                    "unsupported",
                    format!("{}: no OS keychain tool is known for this platform", s.name),
                ));
            };
            let r = run_bounded(&argv, None, Duration::from_secs(10), 16 * 1024)
                .ok_or_else(|| fail("the OS keychain tool is not available"))?;
            if r.code != Some(0) {
                return Err(fail("the keychain has no such item or denied access"));
            }
            r.out.trim_end().to_string()
        }
        _ => return Err(fail("unknown source kind")),
    };
    if v.is_empty() || v.contains('\0') {
        return Err(fail("empty or invalid value"));
    }
    Ok(v)
}

fn sandbox_profile(write: &[String], network: bool) -> String {
    let mut p = String::from("(version 1)\n(allow default)\n(deny file-write*)\n");
    p.push_str("(allow file-write* (literal \"/dev/null\") (literal \"/dev/tty\") (subpath \"/dev/fd\"))\n");
    for w in write {
        p.push_str(&format!("(allow file-write* (subpath {:?}))\n", w));
    }
    if !network {
        p.push_str("(deny network*)\n");
    }
    p
}

/// Is a container runtime reachable? Probed by asking it, never assumed.
fn container_probe() -> Value {
    let ok = run_bounded(
        &["docker", "version", "--format", "{{.Server.Version}}"],
        None,
        Duration::from_secs(8),
        4096,
    );
    match ok {
        Some(r) if r.code == Some(0) && !r.out.trim().is_empty() => {
            json!({"mechanism": "container (docker)",
            "supported": true, "server_version": r.out.trim(),
            "controls": ["file system (read-only root; only cwd and write_paths mounted)", "network (none unless asked)", "capabilities", "privilege escalation", "process count", "memory"],
            "limits": ["shares the host kernel: not a VM boundary", "the image is trusted as given", "the docker daemon runs with its own privileges", "mounted paths are visible inside"]})
        }
        _ => json!({"mechanism": "container (docker)", "supported": false,
            "reason": "docker is not installed or its daemon is not reachable"}),
    }
}

fn container_run(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    let caps = container_probe();
    if caps["supported"] != true {
        return Err(err(
            "unsupported",
            format!(
                "containers are not available here: {}",
                caps["reason"].as_str().unwrap_or("unknown")
            ),
        ));
    }
    let image = str_arg(p, "image")?;
    if image.len() > 200
        || image.starts_with('-')
        || !image
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | ':' | '@' | '-'))
    {
        return Err(err("invalid_params", "image: a plain image reference"));
    }
    // Only an image that is already here: no implicit download of code to run.
    if !run_bounded(
        &["docker", "image", "inspect", image],
        None,
        Duration::from_secs(8),
        4096,
    )
    .is_some_and(|r| r.code == Some(0))
    {
        return Err(err(
            "not_found",
            "that image is not present locally (nothing is pulled implicitly)",
        ));
    }
    let argv: Vec<String> = serde_json::from_value(p["argv"].clone())
        .map_err(|_| err("invalid_params", "argv:[string]"))?;
    if argv.is_empty() || argv.iter().any(|a| a.contains('\0')) {
        return Err(err("invalid_params", "argv: non-empty, no NUL"));
    }
    let canon = |what: &str, w: &str| -> Result<String, crate::proto::ErrorBody> {
        let c = std::fs::canonicalize(w).map_err(|_| {
            err(
                "invalid_params",
                format!("{what} {} does not exist", clip(w, 80)),
            )
        })?;
        if !c.is_dir() || c == Path::new("/") || c.display().to_string().contains([',', ':', '\n'])
        {
            return Err(err(
                "invalid_params",
                format!(
                    "{what} must be an existing directory other than / (no ',' ':' or newline in the path)"
                ),
            ));
        }
        Ok(c.display().to_string())
    };
    let mut writes = vec![];
    for w in p["write_paths"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        writes.push(canon("write path", w)?);
    }
    let cwd = match p["cwd"].as_str() {
        Some(c) => Some(canon("cwd", c)?),
        None => None,
    };
    let network = p["network"] == true;
    let mem = p["memory_mb"].as_u64().unwrap_or(512).clamp(16, 16 * 1024);
    let cpus = p["cpus"].as_f64().unwrap_or(1.0).clamp(0.1, 16.0);
    let (uid, gid) = (crate::platform::sys::uid(), crate::platform::sys::gid());
    let mut full: Vec<String> = [
        "docker",
        "run",
        "--rm",
        "--init",
        "--pull",
        "never",
        "--read-only",
    ]
    .map(String::from)
    .into();
    full.extend(
        [
            "--cap-drop",
            "ALL",
            "--security-opt",
            "no-new-privileges",
            "--pids-limit",
            "256",
            "--tmpfs",
            "/tmp:rw,noexec,nosuid,size=64m",
        ]
        .map(String::from),
    );
    full.extend([
        "--memory".into(),
        format!("{mem}m"),
        "--cpus".into(),
        format!("{cpus}"),
    ]);
    full.extend(["--user".into(), format!("{uid}:{gid}")]);
    full.extend([
        "--network".into(),
        if network { "bridge" } else { "none" }.into(),
    ]);
    for w in &writes {
        full.extend(["--mount".into(), format!("type=bind,source={w},target={w}")]);
    }
    if let Some(c) = &cwd {
        if !writes.contains(c) {
            full.extend([
                "--mount".into(),
                format!("type=bind,source={c},target={c},readonly"),
            ]);
        }
        full.extend(["--workdir".into(), c.clone()]);
    }
    full.push(image.into());
    full.extend(argv);
    let v = rt.call("job.start", json!({"argv": full}))?;
    Ok(
        json!({"job": v["job"], "isolated": true, "mechanism": caps["mechanism"], "controls": caps["controls"],
        "limits": caps["limits"], "network": network, "write_paths": writes, "cwd": cwd, "image": image,
        "memory_mb": mem, "cpus": cpus, "user": format!("{uid}:{gid}")}),
    )
}

/// The command prefix that runs a child confined: macOS `sandbox-exec` (writes and network), Linux
/// `unshare` (network only: a write restriction is `unsupported`). Any other platform has no
/// mechanism and reports `unsupported`.
fn isolation_prefix(
    os: Os,
    write: &[String],
    network: bool,
) -> Result<Vec<String>, crate::proto::ErrorBody> {
    match os {
        Os::Macos => Ok(vec![
            "/usr/bin/sandbox-exec".into(),
            "-p".into(),
            sandbox_profile(write, network),
        ]),
        Os::Linux => {
            if !write.is_empty() {
                return Err(err(
                    "unsupported",
                    "this host's isolation cannot confine writes (network only)",
                ));
            }
            let mut v = vec!["unshare".to_string(), "-r".into()];
            if !network {
                v.push("-n".into());
            }
            Ok(v)
        }
        Os::Other => Err(err(
            "unsupported",
            "no isolation mechanism is implemented for this platform",
        )),
    }
}

fn probe(os: Os) -> Value {
    match os {
        Os::Other => json!({"mechanism": "none", "supported": false, "controls": [], "limits": [],
            "reason": "no isolation mechanism is implemented for this platform"}),
        Os::Macos => {
            let ok = run_bounded(
                &[
                    "/usr/bin/sandbox-exec",
                    "-p",
                    "(version 1)(allow default)(deny network*)",
                    "/usr/bin/true",
                ],
                None,
                Duration::from_secs(5),
                4096,
            )
            .is_some_and(|r| r.code == Some(0));
            json!({"mechanism": "sandbox-exec", "supported": ok, "controls": ["file writes outside write_paths", "network"], "limits": ["sandbox-exec is deprecated by the OS vendor but present", "reads are not restricted", "it does not stop use of already-open descriptors", "it confines one process tree, not the daemon"],
            "reason": if ok { Value::Null } else { json!("sandbox-exec is missing or cannot be applied here (it may already be inside a sandbox)") }})
        }
        Os::Linux => {
            let ok = run_bounded(
                &["unshare", "-rn", "true"],
                None,
                Duration::from_secs(5),
                4096,
            )
            .is_some_and(|r| r.code == Some(0));
            json!({"mechanism": "unshare -rn", "supported": ok, "controls": ["network (new empty network namespace)"], "limits": ["no file-system confinement", "needs unprivileged user namespaces"],
            "reason": if ok { Value::Null } else { json!("unshare or unprivileged user namespaces are not available") }})
        }
    }
}

/// `available_for_children` only where a mechanism exists and ran; `unsupported` where one exists
/// and did not; `unverified` on any platform with no mechanism (never assumed to work).
pub(crate) fn sandbox_class(os: &str, probed_ok: bool) -> &'static str {
    match (matches!(os, "macos" | "linux"), probed_ok) {
        (false, _) => "unverified",
        (true, true) => "available_for_children",
        (true, false) => "unsupported",
    }
}

/// What OS isolation exists on this host and what it covers, for `core.info` and setup (F09).
/// Probed once by running the mechanism on a no-op; a platform Seyal has no mechanism for is
/// `unverified`, never assumed. It says nothing about managed callers: they are same-user.
pub(crate) fn sandbox_status() -> Value {
    static S: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    S.get_or_init(|| {
        let os = std::env::consts::OS;
        let p = probe(Os::current());
        let known = matches!(os, "macos" | "linux");
        let status = sandbox_class(os, p["supported"] == true);
        json!({"os": os, "status": status, "mechanism": if known { p["mechanism"].clone() } else { Value::Null },
            "verified_by": if known { "ran the mechanism on a no-op on this host" } else { "no mechanism is implemented for this platform; nothing was probed" },
            "reason": if status == "available_for_children" { Value::Null } else if known { p["reason"].clone() } else { json!("platform not covered") },
            "limits": if known { p["limits"].clone() } else { json!([]) },
            "applies_to": "processes started with isolation.run only",
            "managed_callers": "not run inside it: MCP adapters, plugins and agents are same-user and not isolated"})
    })
    .clone()
}

fn ps_rows() -> Option<Vec<(i32, i32, f64, u64)>> {
    let r = run_bounded(
        &["ps", "-A", "-o", "pid=,pgid=,%cpu=,rss=,stat="],
        None,
        Duration::from_secs(5),
        8 << 20,
    )?;
    (r.code == Some(0)).then(|| {
        r.out
            .lines()
            .filter_map(|l| {
                let mut f = l.split_whitespace();
                let row = (
                    f.next()?.parse().ok()?,
                    f.next()?.parse().ok()?,
                    f.next()?.parse().ok()?,
                    f.next()?.parse().ok()?,
                );
                // A zombie has ended: it holds no memory and is not a running process.
                (!f.next().is_some_and(|s| s.starts_with('Z'))).then_some(row)
            })
            .collect()
    })
}

const SIGN_NAMESPACE: &str = "seyal-release";

/// `1.2.3` style versions as comparable numbers; anything else is not a version.
fn parse_version(v: &str) -> Option<Vec<u64>> {
    let parts: Vec<u64> = v
        .split('.')
        .map(|x| x.parse().ok())
        .collect::<Option<_>>()?;
    (!parts.is_empty() && parts.len() <= 4).then_some(parts)
}

/// Verifies `data` against an OpenSSH signature with `ssh-keygen -Y verify`, trusting only the
/// pinned `allowed` signers. All three arrive as bytes the caller already read (the data is piped
/// to the tool, the other two are written to a private temporary directory), so the signature is
/// checked against exactly the bytes that were parsed, whatever happens to the paths meanwhile.
/// Returns the principal that signed, or why not.
fn ssh_verify(data: &[u8], sig: &[u8], allowed: &[u8], identity: &str) -> Result<String, String> {
    use std::{io::Write, os::unix::fs::DirBuilderExt};
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "seyal-verify-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|e| format!("cannot make a private directory: {e}"))?;
    let result = (|| {
        let (sig_f, allowed_f) = (dir.join("sig"), dir.join("allowed"));
        std::fs::write(&sig_f, sig).map_err(|e| e.to_string())?;
        std::fs::write(&allowed_f, allowed).map_err(|e| e.to_string())?;
        let mut child = crate::childenv::command("ssh-keygen")
            .args(["-Y", "verify", "-f"])
            .arg(&allowed_f)
            .args(["-I", identity, "-n", SIGN_NAMESPACE, "-s"])
            .arg(&sig_f)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|_| {
                "ssh-keygen is not available, so a signature cannot be checked here".to_string()
            })?;
        if let Some(mut si) = child.stdin.take() {
            let _ = si.write_all(data);
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout)
                .trim()
                .chars()
                .take(200)
                .collect())
        } else {
            Err("the signature does not verify against the pinned signers".to_string())
        }
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn update_check(rt: &Arc<Runtime>, p: &Value) -> CallResult {
    use std::io::Read;
    let raw = {
        let mut b = vec![];
        rt.open_read(str_arg(p, "manifest")?)?
            .take(256 * 1024 + 1)
            .read_to_end(&mut b)
            .map_err(|_| err("not_found", "manifest not readable"))?;
        b
    };
    if raw.len() > 256 * 1024 {
        return Err(err("invalid_params", "manifest is over 256 KiB"));
    }
    let m: Value = serde_json::from_slice(&raw)
        .map_err(|e| err("invalid_params", format!("manifest is not JSON: {e}")))?;
    let version = m["version"]
        .as_str()
        .and_then(parse_version)
        .ok_or_else(|| err("invalid_params", "manifest.version must look like 1.2.3"))?;
    let channel = m["channel"].as_str().unwrap_or("");
    if channel != "stable" && channel != "preview" {
        return Err(err(
            "invalid_params",
            "manifest.channel is stable or preview",
        ));
    }
    let schema = m["state_schema"].as_u64().ok_or_else(|| {
        err(
            "invalid_params",
            "manifest.state_schema (number) is required",
        )
    })?;
    // Signature: pinned signers only. No signature, no install.
    let signature = match (p["signature"].as_str(), p["allowed_signers"].as_str()) {
        (Some(s), Some(a)) => {
            let slurp = |path: &str| -> Result<Vec<u8>, crate::proto::ErrorBody> {
                let mut b = vec![];
                rt.open_read(path)?
                    .take(256 * 1024)
                    .read_to_end(&mut b)
                    .map_err(|_| err("not_found", "file not readable"))?;
                Ok(b)
            };
            match ssh_verify(
                &raw,
                &slurp(s)?,
                &slurp(a)?,
                p["identity"].as_str().unwrap_or("seyal-release"),
            ) {
                Ok(who) => json!({"good": true, "signer": who, "namespace": SIGN_NAMESPACE}),
                Err(why) => json!({"good": false, "reason": why}),
            }
        }
        _ => json!({"good": false, "reason": "no signature and allowed_signers were given"}),
    };
    let configured = rt.more.d.locked().secure.channel.clone();
    // A preview build is only offered to someone who opted in; stable is fine for everyone.
    let channel_ok = channel == "stable" || configured == "preview";
    let current = parse_version(env!("CARGO_PKG_VERSION")).unwrap_or_default();
    let newer = version > current;
    // Files named in the manifest are matched by checksum to what was downloaded.
    let mut files = vec![];
    let mut files_ok = true;
    for f in p["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(32)
    {
        let path = rt.authorize_read(f)?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let listed = m["files"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|e| e["name"] == name.as_str());
        let mut h = Sha256::new();
        let mut file = rt.open_read(f)?;
        let mut buf = [0u8; 65536];
        loop {
            let n = file.read(&mut buf).map_err(|e| err("io", e.to_string()))?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
        let got: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        let ok = listed.is_some_and(|e| {
            e["sha256"]
                .as_str()
                .is_some_and(|w| w.eq_ignore_ascii_case(&got))
        });
        files_ok &= ok;
        files.push(json!({"name": name, "listed": listed.is_some(), "match": ok, "sha256": got}));
    }
    let ours = crate::store_schema::LAYOUT_SCHEMA as u64;
    let state = if schema == ours {
        json!({"compatible": true, "migration": "none"})
    } else if schema > ours {
        json!({"compatible": true, "migration": format!("state schema {ours} migrates forward to {schema} with a backup (state.info); state.rollback restores it for the older build")})
    } else {
        json!({"compatible": false, "migration": format!("the release writes state schema {schema}, older than {ours}: a downgrade is not supported")})
    };
    let running = rt
        .call("job.list", json!({}))
        .ok()
        .and_then(|v| {
            v.as_array()
                .map(|a| a.iter().filter(|j| j["state"] == "running").count())
        })
        .unwrap_or(0);
    let sessions = rt.sessions.locked().len();
    let why_not: Vec<&str> = [
        (signature["good"] != true).then_some("signature not verified"),
        (!channel_ok).then_some("channel not opted in"),
        (!newer).then_some("not newer than this build"),
        (!files_ok).then_some("a file does not match the manifest"),
        (state["compatible"] != true).then_some("state schema not compatible"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let can_install =
        signature["good"] == true && channel_ok && newer && files_ok && state["compatible"] == true;
    Ok(
        json!({"performed": "offline check of local files", "network": false, "current": env!("CARGO_PKG_VERSION"), "offered": m["version"],
        "channel": {"configured": configured, "offered": channel, "allowed": channel_ok},
        "newer": newer, "signature": signature, "files": files, "files_ok": files_ok, "state": state,
        "restart_impact": {"running_jobs": running, "sessions": sessions,
            "note": "installing replaces binaries only; the running daemon keeps the old one until restarted, and a restart ends running jobs and cold-restores panes as new shells (handoff.plan lists them)"},
        "install_allowed": can_install, "installs": false,
        "why_not": why_not}),
    )
}

/// CPU count, load and memory of this machine, from the OS itself.
fn host_resources() -> Value {
    let cpus = online_cpus();
    let load = load_average(Os::current());
    let (mem, mem_src) = memory(Os::current());
    json!({"at_ms": now_ms(),
        "cpus": cpus,
        "load_average": load.map(|l| json!({"1m": l[0], "5m": l[1], "15m": l[2]})),
        "load_source": "the kernel's load average (/proc/loadavg, or sysctl vm.loadavg on macOS): runnable and waiting tasks averaged over time, not a CPU percentage",
        "memory": mem, "memory_source": mem_src,
        "note": "a sample of this moment on this host; nothing is estimated or carried over"})
}

/// The processors online: `sysconf(_SC_NPROCESSORS_ONLN)` on Linux (not narrowed by affinity or a
/// cgroup quota), the standard library's count elsewhere. An error or an unsupported answer is no
/// count.
#[cfg(target_os = "linux")]
fn online_cpus() -> Option<i64> {
    nix::unistd::sysconf(nix::unistd::SysconfVar::_NPROCESSORS_ONLN)
        .ok()
        .flatten()
        .filter(|n| *n > 0)
}

#[cfg(not(target_os = "linux"))]
fn online_cpus() -> Option<i64> {
    std::thread::available_parallelism()
        .ok()
        .map(|n| n.get() as i64)
}

/// The 1, 5 and 15 minute load averages as the kernel reports them: `/proc/loadavg` on Linux
/// (`0.52 0.58 0.59 1/467 12345`), `sysctl -n vm.loadavg` on macOS (`{ 0.52 0.58 0.59 }`).
fn load_average(os: Os) -> Option<[f64; 3]> {
    let text = match os {
        Os::Linux => std::fs::read_to_string("/proc/loadavg").ok()?,
        Os::Macos => {
            run_bounded(
                &["sysctl", "-n", "vm.loadavg"],
                None,
                Duration::from_secs(3),
                256,
            )
            .filter(|r| r.code == Some(0))?
            .out
        }
        Os::Other => return None,
    };
    let mut nums = text
        .split(|c: char| c.is_whitespace() || c == '{' || c == '}')
        .filter(|t| !t.is_empty())
        .map(|t| t.parse::<f64>().ok());
    Some([nums.next()??, nums.next()??, nums.next()??])
}

fn memory(os: Os) -> (Value, &'static str) {
    let none = |why: &str| (json!({"supported": false, "reason": why}), "none");
    match os {
        Os::Other => none("no memory probe is implemented for this platform"),
        Os::Macos => {
            let sysctl = |k: &str| {
                run_bounded(&["sysctl", "-n", k], None, Duration::from_secs(3), 256)
                    .filter(|r| r.code == Some(0))
                    .and_then(|r| r.out.trim().parse::<u64>().ok())
            };
            let vm = run_bounded(&["vm_stat"], None, Duration::from_secs(3), 8192)
                .filter(|r| r.code == Some(0));
            let (Some(total), Some(vm)) = (sysctl("hw.memsize"), vm) else {
                return none("sysctl or vm_stat is not available");
            };
            let page: u64 = vm
                .out
                .split("page size of ")
                .nth(1)
                .and_then(|s| s.split_whitespace().next())
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let pages = |name: &str| -> Option<u64> {
                vm.out
                    .lines()
                    .find(|l| l.starts_with(name))?
                    .split(':')
                    .nth(1)?
                    .trim()
                    .trim_end_matches('.')
                    .parse()
                    .ok()
            };
            let by = |name: &str| pages(name).map(|n| n * page);
            if page == 0 {
                return none("vm_stat reported no page size");
            }
            (
                json!({"supported": true, "total_bytes": total, "free_bytes": by("Pages free"), "inactive_bytes": by("Pages inactive"),
                "wired_bytes": by("Pages wired down"), "compressed_bytes": by("Pages occupied by compressor")}),
                "sysctl hw.memsize and vm_stat",
            )
        }
        Os::Linux => {
            let Ok(t) = std::fs::read_to_string("/proc/meminfo") else {
                return none("/proc/meminfo is not readable");
            };
            let kb = |k: &str| -> Option<u64> {
                t.lines()
                    .find(|l| l.starts_with(k))?
                    .split_whitespace()
                    .nth(1)?
                    .parse::<u64>()
                    .ok()
                    .map(|v| v * 1024)
            };
            (
                json!({"supported": kb("MemTotal:").is_some(), "total_bytes": kb("MemTotal:"), "available_bytes": kb("MemAvailable:"), "free_bytes": kb("MemFree:")}),
                "/proc/meminfo",
            )
        }
    }
}

fn self_cpu_secs() -> Option<f64> {
    let r = run_bounded(
        &[
            "ps",
            "-o",
            "cputime=",
            "-p",
            &std::process::id().to_string(),
        ],
        None,
        Duration::from_secs(3),
        256,
    )?;
    let t = r.out.trim();
    let mut secs = 0.0;
    for part in t.split(':') {
        secs = secs * 60.0 + part.replace(',', ".").parse::<f64>().ok()?;
    }
    Some(secs)
}

/// `allow`: absolute executable paths, each a string or `{path, sha256?}`; stored canonical.
#[allow(
    clippy::type_complexity,
    reason = "one-use pair returned to a single caller"
)]
fn parse_allow(
    v: &Value,
) -> Result<(Vec<String>, std::collections::BTreeMap<String, String>), crate::proto::ErrorBody> {
    let bad = || {
        err(
            "invalid_params",
            "allow: [absolute executable path | {path, sha256?}], at least one; names alone are not accepted",
        )
    };
    let items = v
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 16)
        .ok_or_else(bad)?;
    let (mut paths, mut hashes) = (vec![], std::collections::BTreeMap::new());
    for it in items {
        let (path, hash) = match it {
            Value::String(s) => (s.as_str(), None),
            Value::Object(_) => (it["path"].as_str().ok_or_else(bad)?, it["sha256"].as_str()),
            _ => return Err(bad()),
        };
        if !Path::new(path).is_absolute() {
            return Err(bad());
        }
        let c = std::fs::canonicalize(path)
            .ok()
            .filter(|c| c.is_file())
            .ok_or_else(|| {
                err(
                    "invalid_params",
                    format!("{} is not an existing file", clip(path, 80)),
                )
            })?
            .display()
            .to_string();
        if let Some(h) = hash {
            if h.len() != 64 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(err("invalid_params", "sha256 is 64 hex characters"));
            }
            hashes.insert(c.clone(), h.to_lowercase());
        }
        if !paths.contains(&c) {
            paths.push(c);
        }
    }
    Ok((paths, hashes))
}

/// The canonical absolute path `argv[0]` would execute: absolute as given, relative to `cwd`
/// when it has a slash, else the first match on `PATH`.
fn resolve_exe(
    arg0: Option<&str>,
    cwd: Option<&str>,
) -> Result<std::path::PathBuf, crate::proto::ErrorBody> {
    let a = arg0
        .filter(|a| !a.is_empty())
        .ok_or_else(|| err("invalid_params", "argv is empty"))?;
    let found = if a.contains('/') {
        let p = Path::new(a);
        if p.is_absolute() {
            Some(p.to_path_buf())
        } else {
            cwd.map(|c| Path::new(c).join(p))
        }
    } else {
        std::env::var_os("PATH").and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|d| d.join(a))
                .find(|c| c.is_file())
        })
    };
    found
        .and_then(|f| std::fs::canonicalize(f).ok())
        .filter(|c| c.is_file())
        .ok_or_else(|| {
            err(
                "not_found",
                format!("cannot resolve executable {}", clip(a, 80)),
            )
        })
}

fn file_sha256(p: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let b = std::fs::read(p).ok()?;
    Some(
        Sha256::digest(&b)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect(),
    )
}

fn dispatch(rt: &Arc<Runtime>, m: &str, p: Value) -> CallResult {
    match m {
        "secret.set" => {
            let name = str_arg(&p, "name")?.to_string();
            if !valid_env(&name.to_uppercase()) || name.len() > 64 {
                return Err(err("invalid_params", "name: letters, digits, underscore"));
            }
            let (allow, hashes) = parse_allow(&p["allow"])?;
            let src = &p["source"];
            let kind = src["kind"].as_str().unwrap_or("");
            let ok = match kind {
                "env" => src["var"].as_str().is_some_and(valid_env),
                "file" => src["path"]
                    .as_str()
                    .is_some_and(|f| Path::new(f).is_absolute()),
                "keychain" => keychain_source_ok(src),
                _ => false,
            };
            if !ok {
                return Err(err(
                    "invalid_params",
                    "source: {kind:'env',var} | {kind:'file',path (absolute)} | {kind:'keychain',service,account}",
                ));
            }
            let mut g = rt.more.d.locked();
            g.secure.secrets.retain(|s| s.name != name);
            if g.secure.secrets.len() >= 64 {
                return Err(err("limit", "too many secrets"));
            }
            g.secure.secrets.push(Secret {
                name: name.clone(),
                source: src.clone(),
                allow,
                hashes,
            });
            drop(g);
            rt.more.save();
            Ok(json!({"name": name, "stored": "reference only"}))
        }
        "secret.list" => Ok(json!(
            rt.more
                .d
                .locked()
                .secure
                .secrets
                .iter()
                .map(|s| json!({"name": s.name, "kind": s.source["kind"], "allow": s.allow}))
                .collect::<Vec<_>>()
        )),
        "secret.remove" => {
            let n = str_arg(&p, "name")?;
            let mut g = rt.more.d.locked();
            let before = g.secure.secrets.len();
            g.secure.secrets.retain(|s| s.name != n);
            if before == g.secure.secrets.len() {
                return Err(err("not_found", "no such secret"));
            }
            drop(g);
            rt.more.save();
            Ok(json!({"removed": n}))
        }
        "secret.job" => {
            let argv: Vec<String> = serde_json::from_value(p["argv"].clone())
                .map_err(|_| err("invalid_params", "argv:[string]"))?;
            // The grant binds to the file that will actually run: resolve it once, check that
            // path (and hash, if granted), and run exactly that path.
            let exe_path = resolve_exe(argv.first().map(String::as_str), p["cwd"].as_str())?;
            let exe = exe_path.display().to_string();
            let mut argv = argv;
            argv[0] = exe.clone();
            let asks: Vec<Value> = p["secrets"].as_array().cloned().unwrap_or_default();
            if asks.is_empty() || asks.len() > 8 {
                return Err(err("invalid_params", "1-8 secrets"));
            }
            let mut env = serde_json::Map::new();
            for a in &asks {
                let (name, var) = (
                    a["name"].as_str().unwrap_or(""),
                    a["env"].as_str().unwrap_or(""),
                );
                if !valid_env(var) || env.contains_key(var) {
                    return Err(err(
                        "invalid_params",
                        "env must be a distinct UPPER_CASE variable name",
                    ));
                }
                let s = rt
                    .more
                    .d
                    .locked()
                    .secure
                    .secrets
                    .iter()
                    .find(|s| s.name == name)
                    .cloned()
                    .ok_or_else(|| err("not_found", format!("no secret {name}")))?;
                if !s.allow.contains(&exe) {
                    return Err(err("denied", format!("{name} is not granted to {exe}")));
                }
                if let Some(want) = s.hashes.get(&exe)
                    && file_sha256(&exe_path).as_deref() != Some(want.as_str())
                {
                    return Err(err(
                        "denied",
                        format!("{exe} does not match the hash {name} was granted to"),
                    ));
                }
                env.insert(var.into(), json!(resolve(&s)?));
            }
            let mut sp = json!({"argv": argv, "env": env});
            if let Some(c) = p["cwd"].as_str() {
                sp["cwd"] = json!(c);
            }
            let v = rt.call("job.start", sp)?;
            Ok(
                json!({"job": v["job"], "injected": env.keys().collect::<Vec<_>>(), "values_logged": false, "note": "the program can still print its own environment; grant only programs you trust"}),
            )
        }
        "isolation.capabilities" => {
            let mut v = probe(Os::current());
            v["container"] = container_probe();
            Ok(v)
        }
        "isolation.run" if p["mechanism"] == "container" => container_run(rt, &p),
        "isolation.run" => {
            let caps = probe(Os::current());
            if caps["supported"] != true {
                return Err(err(
                    "unsupported",
                    format!(
                        "isolation is not available here: {}",
                        caps["reason"].as_str().unwrap_or("unknown")
                    ),
                ));
            }
            let argv: Vec<String> = serde_json::from_value(p["argv"].clone())
                .map_err(|_| err("invalid_params", "argv:[string]"))?;
            if argv.is_empty() {
                return Err(err("invalid_params", "argv is empty"));
            }
            let network = p["network"] == true;
            let mut write = vec![];
            for w in p["write_paths"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                let c = std::fs::canonicalize(w).map_err(|_| {
                    err("invalid_params", format!("{} does not exist", clip(w, 80)))
                })?;
                write.push(c.display().to_string());
            }
            let mut full = isolation_prefix(Os::current(), &write, network)?;
            full.extend(argv);
            let mut sp = json!({"argv": full});
            if let Some(c) = p["cwd"].as_str() {
                sp["cwd"] = json!(c);
            }
            let v = rt.call("job.start", sp)?;
            Ok(
                json!({"job": v["job"], "isolated": true, "mechanism": caps["mechanism"], "controls": caps["controls"], "limits": caps["limits"], "network": network, "write_paths": write}),
            )
        }
        "resource.sessions" => {
            let rows = ps_rows().ok_or_else(|| err("unsupported", "ps is not available"))?;
            let at = now_ms();
            let mut ids: Vec<String> = rt.sessions.locked().keys().cloned().collect();
            ids.sort();
            let out: Vec<Value> = ids
                .iter()
                .map(|id| {
                    let pid = rt.session(id).and_then(|s| s.pids().0).map(|p| p as i32);
                    match pid {
                        Some(pid) => {
                            let group: Vec<_> = rows.iter().filter(|r| r.1 == pid || r.0 == pid).collect();
                            if group.is_empty() {
                                json!({"session": id, "measured": false, "reason": "the process is gone"})
                            } else {
                                json!({"session": id, "measured": true, "processes": group.len(), "cpu_percent": (group.iter().map(|r| r.2).sum::<f64>() * 10.0).round() / 10.0,
                                    "rss_kib": group.iter().map(|r| r.3).sum::<u64>(), "group": pid})
                            }
                        }
                        None => json!({"session": id, "measured": false, "reason": "no process id"}),
                    }
                })
                .collect();
            Ok(
                json!({"at_ms": at, "source": "ps", "sessions": out, "daemon": {"pid": std::process::id(), "rss_kib": rows.iter().find(|r| r.0 == std::process::id() as i32).map(|r| r.3)},
                "note": "cpu is ps's own figure (an average over the process's life on some systems); processes that left the group are not counted"}),
            )
        }
        "resource.host" => Ok(host_resources()),
        "power.report" => {
            let w = p["window_ms"].as_u64().unwrap_or(1000).clamp(200, 5000);
            let a = self_cpu_secs();
            std::thread::sleep(Duration::from_millis(w));
            let b = self_cpu_secs();
            let used = a.zip(b).map(|(a, b)| (b - a).max(0.0));
            let busy = {
                let g = rt.more.d.locked();
                !g.sched.schedules.is_empty()
                    || !g.sched.subs.is_empty()
                    || g.dispatch.policy.mode == "auto"
            };
            Ok(
                json!({"at_ms": now_ms(), "window_ms": w, "daemon_cpu_seconds": used, "daemon_cpu_percent_of_one_core": used.map(|u| (u * 1000.0 / w as f64 * 100.0).round() / 100.0),
                "source": "ps cputime of this daemon over the window, resolution about 10 ms",
                "background": {"threads": ["bell watcher 150ms", "expiry/job sweeper 100ms", "more driver 500ms"], "driver_runs_work_only_when": "schedules, subscriptions or auto dispatch exist", "driver_has_work": busy},
                "clients": "sleeping clients hold no timers here; redraw throttling and reduced motion belong to the terminal client",
                "note": "a measurement of this moment on this host, not a guarantee"}),
            )
        }
        "diagnostics.bundle" => {
            let literals = rt.redactions();
            let health = rt.call("core.health", json!({})).unwrap_or(Value::Null);
            let mut settings = rt.call("settings.list", json!({})).unwrap_or(Value::Null);
            // The bundle is one frame: the schema text (`allowed`, `example`) is in settings.list.
            if let Some(rows) = settings.as_array_mut() {
                for row in rows.iter_mut().filter_map(Value::as_object_mut) {
                    row.remove("allowed");
                    row.remove("example");
                }
            }
            let mut cut = Sections::default();
            // The bundle is a document of sections that grow with the registry and the history
            // (settings, their origins, hosts, agents, connections): each has a byte budget, a
            // section that does not fit keeps its first rows and says so (see `Sections`).
            let settings = cut.rows("settings", settings.as_array().cloned(), SECTION_SETTINGS);
            let hosts = rt.call("host.list", json!({})).ok().and_then(|v| {
                cut.rows(
                    "hosts",
                    v.as_array()
                        .map(|a| a.iter().map(|h| h["name"].clone()).collect()),
                    SECTION_SMALL,
                )
                .into()
            });
            let agents: Vec<Value> = rt.call("agent.list", json!({})).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().map(|a| json!({"agent": a["agent"], "kind": a["kind"], "state": a["state"], "source": a["source"]})).collect();
            let all_agents = agents.len();
            // Why each agent was classified as it was: rule, evidence (already redacted) and the
            // manifest it came from; and where each setting came from.
            // The explanations and origins are only gathered for what the bundle keeps.
            let agents = cut.rows("agents", Some(agents), SECTION_SMALL);
            let detections: Vec<Value> = agents
                .iter()
                .filter_map(|a| a["agent"].as_str())
                .filter_map(|n| rt.call("agent.explain", json!({"agent": n})).ok())
                .collect();
            let detections = cut.rows("detections", Some(detections), SECTION_DETECTIONS);
            let config: Vec<Value> = settings
                .iter()
                .filter_map(|s| s["key"].as_str())
                .filter_map(|k| {
                    rt.call("config.origin", json!({"key": k}))
                        .ok()
                        .map(|o| json!({"key": k, "origin": o}))
                })
                .collect();
            let config = cut.rows("config_sources", Some(config), SECTION_ORIGINS);
            let mut conns = rt.st.conns.view();
            for k in ["live", "recent"] {
                if let Some(rows) = conns[k].as_array().cloned() {
                    conns[k] =
                        json!(cut.rows(&format!("connections.{k}"), Some(rows), SECTION_CONNS));
                }
            }
            let resources = dispatch(rt, "resource.sessions", json!({}))
                .ok()
                .map(|mut v| {
                    for k in ["sessions", "items", "rows"] {
                        if let Some(rows) = v[k].as_array().cloned() {
                            v[k] = json!(cut.rows(
                                &format!("resources.{k}"),
                                Some(rows),
                                SECTION_SMALL
                            ));
                        }
                    }
                    v
                });
            let doc = json!({"schema": "seyal.diagnostics/1", "connections": conns, "detections": detections, "config_sources": config, "at_ms": now_ms(), "version": env!("CARGO_PKG_VERSION"), "protocol": crate::proto::VERSION, "platform": std::env::consts::OS, "arch": std::env::consts::ARCH,
                "state_dir_set": rt.st.dir.is_some(), "health": health, "settings": settings, "hosts": hosts, "agents": agents, "sessions": rt.sessions.locked().len(), "agents_total": all_agents,
                "agent_detection": "per-agent state shows its source (observed or reported); see agent.explain for the reasoning",
                "resources": resources, "truncation": cut.report(), "redaction": "likely credentials and the configured patterns are removed; home directory paths are shortened"});
            let mut text = scrub(&doc.to_string(), &literals);
            if let Some(h) = std::env::var_os("HOME")
                .and_then(|h| h.into_string().ok())
                .filter(|h| h.len() > 1)
            {
                text = text.replace(&h, "~");
            }
            let doc: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            match p["path"].as_str() {
                Some(path) => {
                    if p["confirm"] != true || !Path::new(path).is_absolute() {
                        return Err(err(
                            "confirm_required",
                            "give an absolute path and confirm:true to write the bundle",
                        ));
                    }
                    crate::private::write_durable(Path::new(path), text.as_bytes())
                        .map_err(|e| err("io", e.to_string()))?;
                    Ok(json!({"written": path, "bytes": text.len()}))
                }
                None => Ok(doc),
            }
        }
        "update.channel" => {
            if let Some(c) = p["set"].as_str() {
                if !matches!(c, "stable" | "preview") {
                    return Err(err("invalid_params", "stable|preview"));
                }
                rt.more.d.locked().secure.channel = c.into();
                rt.more.save();
            }
            Ok(
                json!({"channel": rt.more.d.locked().secure.channel, "default": "stable", "network": false}),
            )
        }
        "update.check" if !p["manifest"].is_null() => update_check(rt, &p),
        "update.check" => Ok(
            json!({"network": false, "performed": false, "channel": rt.more.d.locked().secure.channel, "current": env!("CARGO_PKG_VERSION"),
            "design": {"manifest": "a signed JSON manifest per channel listing version, file name, SHA-256 and a minimum compatible state schema", "verify": "download out of band, check the signature with a key you pinned, then update.verify for the checksum",
                "migration": format!("state schema {} migrates forward with a backup (state.info); a downgrade uses state.rollback", crate::store_schema::LAYOUT_SCHEMA),
                "restart_impact": "replacing the binary needs a restart; handoff.plan lists the processes a cold restart ends"}}),
        ),
        "update.verify" => {
            use std::io::Read;
            let (path, want) = (str_arg(&p, "path")?, str_arg(&p, "sha256")?.to_lowercase());
            if want.len() != 64 || !want.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(err("invalid_params", "sha256 must be 64 hex characters"));
            }
            let mut f = rt.open_read(path)?;
            let (mut h, mut buf) = (Sha256::new(), [0u8; 65536]);
            loop {
                let n = f.read(&mut buf).map_err(|e| err("io", e.to_string()))?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            let got: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
            Ok(
                json!({"match": got == want, "sha256": got, "signature": "not checked here: verify the manifest signature separately"}),
            )
        }
        other => Err(err("unknown_method", other.to_string())),
    }
}

#[cfg(test)]
mod sandbox_tests {
    use super::sandbox_class;

    #[test]
    fn a_platform_without_a_mechanism_is_unverified_and_a_failed_probe_is_unsupported() {
        assert_eq!(sandbox_class("windows", true), "unverified");
        assert_eq!(sandbox_class("freebsd", false), "unverified");
        assert_eq!(sandbox_class("macos", true), "available_for_children");
        assert_eq!(sandbox_class("linux", false), "unsupported");
    }
}

#[cfg(test)]
mod platform_tests {
    use super::*;

    /// Every OS-specific operation has an arm per platform; a platform with no implementation is a
    /// typed `unsupported` (or `supported:false` with a reason in a probe), never another OS's tool.
    #[test]
    fn keychain_lookup_is_per_platform_and_unsupported_elsewhere() {
        let mac = keychain_argv(Os::Macos, "svc", "acct", Some("login.keychain")).unwrap();
        assert_eq!(mac[0], "security");
        assert_eq!(mac.last(), Some(&"login.keychain"));
        let linux = keychain_argv(Os::Linux, "svc", "acct", Some("ignored")).unwrap();
        assert_eq!(linux[0], "secret-tool");
        assert!(!linux.contains(&"ignored"));
        assert!(keychain_argv(Os::Other, "svc", "acct", None).is_none());
        #[cfg(target_os = "macos")]
        assert_eq!(
            keychain_argv(Os::current(), "s", "a", None).unwrap()[0],
            "security"
        );
    }

    #[test]
    fn keychain_names_may_not_look_like_options() {
        assert!(keychain_source_ok(&json!({"service": "s", "account": "a"})));
        assert!(!keychain_source_ok(
            &json!({"service": "--help", "account": "a"})
        ));
        assert!(!keychain_source_ok(
            &json!({"service": "s", "account": "-x"})
        ));
        assert!(!keychain_source_ok(&json!({"service": "", "account": "a"})));
    }

    #[test]
    fn isolation_command_is_per_platform_and_unsupported_elsewhere() {
        let mac = isolation_prefix(Os::Macos, &["/tmp".into()], false).unwrap();
        assert_eq!(mac[0], "/usr/bin/sandbox-exec");
        let linux = isolation_prefix(Os::Linux, &[], false).unwrap();
        assert_eq!(linux, ["unshare", "-r", "-n"]);
        assert_eq!(
            isolation_prefix(Os::Linux, &[], true).unwrap(),
            ["unshare", "-r"]
        );
        // Linux isolation here confines the network only: a write restriction is unsupported.
        let w = isolation_prefix(Os::Linux, &["/tmp".into()], false).unwrap_err();
        assert_eq!(w.code, "unsupported");
        let other = isolation_prefix(Os::Other, &[], false).unwrap_err();
        assert_eq!(other.code, "unsupported");
        #[cfg(target_os = "macos")]
        assert_eq!(
            isolation_prefix(Os::current(), &[], false).unwrap()[0],
            "/usr/bin/sandbox-exec"
        );
    }

    #[test]
    fn probes_report_unsupported_with_a_reason_on_a_platform_without_a_mechanism() {
        let p = probe(Os::Other);
        assert_eq!(p["supported"], false);
        assert!(p["reason"].as_str().is_some_and(|r| !r.is_empty()));
        assert_eq!(sandbox_class("freebsd", false), "unverified");
        let (m, src) = memory(Os::Other);
        assert_eq!(m["supported"], false);
        assert!(m["reason"].as_str().is_some_and(|r| !r.is_empty()));
        assert_eq!(src, "none");
    }
}

/// Byte budgets of the sections of `diagnostics.bundle`. Their sum plus the fixed fields stays well
/// under the metadata frame class (512 KiB) the reply is read under, whatever the settings
/// registry, the history or the number of agents has grown to.
const SECTION_SETTINGS: usize = 96 * 1024;
const SECTION_ORIGINS: usize = 48 * 1024;
const SECTION_DETECTIONS: usize = 64 * 1024;
const SECTION_CONNS: usize = 24 * 1024;
const SECTION_SMALL: usize = 24 * 1024;

/// What each bounded section of the bundle kept: `kept` of `total` rows, `truncated` when rows
/// were left out (always the later ones), so a reader never mistakes a cut section for a whole one.
#[derive(Default)]
struct Sections(serde_json::Map<String, Value>);

impl Sections {
    /// The leading rows of `rows` that fit in `budget` bytes of JSON.
    fn rows(&mut self, name: &str, rows: Option<Vec<Value>>, budget: usize) -> Vec<Value> {
        let rows = rows.unwrap_or_default();
        let total = rows.len();
        let mut used = 0usize;
        let kept: Vec<Value> = rows
            .into_iter()
            .take_while(|r| {
                used += r.to_string().len() + 1;
                used <= budget
            })
            .collect();
        self.0.insert(
            name.into(),
            json!({"kept": kept.len(), "total": total, "truncated": kept.len() < total,
                "budget_bytes": budget}),
        );
        kept
    }

    fn report(self) -> Value {
        let truncated = self.0.values().any(|v| v["truncated"] == true);
        json!({"truncated": truncated, "sections": self.0,
            "limit_bytes": seyal_protocol::limits::METADATA_FRAME_BYTES})
    }
}

#[cfg(test)]
mod bundle_section_tests {
    use super::*;

    #[test]
    fn a_huge_section_keeps_its_first_rows_within_budget_and_says_it_was_cut() {
        let mut cut = Sections::default();
        let rows: Vec<Value> = (0..20_000)
            .map(|i| json!({"key": format!("setting.{i}"), "description": "x".repeat(200)}))
            .collect();
        let kept = cut.rows("settings", Some(rows.clone()), SECTION_SETTINGS);
        assert!(kept.len() < rows.len() && !kept.is_empty());
        assert_eq!(kept[0], rows[0], "the leading rows are the ones kept");
        let bytes: usize = kept.iter().map(|r| r.to_string().len() + 1).sum();
        assert!(bytes <= SECTION_SETTINGS, "{bytes}");
        // A small section is kept whole and reported as not cut.
        cut.rows("hosts", Some(vec![json!("a"), json!("b")]), SECTION_SMALL);
        let report = cut.report();
        assert_eq!(report["truncated"], true);
        assert_eq!(report["sections"]["settings"]["total"], 20_000);
        assert_eq!(report["sections"]["settings"]["truncated"], true);
        assert_eq!(report["sections"]["hosts"]["truncated"], false);
        assert_eq!(report["sections"]["hosts"]["kept"], 2);
    }

    #[test]
    fn the_section_budgets_leave_the_whole_bundle_inside_the_metadata_frame() {
        let sections = SECTION_SETTINGS
            + SECTION_ORIGINS
            + SECTION_DETECTIONS
            + 2 * SECTION_CONNS
            + 4 * SECTION_SMALL;
        assert!(
            sections + 64 * 1024 < seyal_protocol::limits::METADATA_FRAME_BYTES,
            "{sections}"
        );
    }
}
