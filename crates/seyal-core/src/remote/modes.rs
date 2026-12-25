//! Remote-adjacent helpers that need no network transport of their own (REMOTE-010/015/017/021/024).
//!
//! Server modes: only the personal same-user socket exists; the others are reported unsupported
//! with their trust boundaries. SSH service mode is configuration generation: it never starts a
//! listener. Remote files come through the verified copy action into a private directory and are
//! opened only on an explicit request that did not originate in terminal output. Clipboard
//! requests follow a per-host, per-direction policy; terminal escape requests never read.
//! Composition records keep the exact execution host on every item.

use crate::sync::LockExt;
use std::{path::Path, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::access;
use crate::childenv::run_bounded;
use crate::platform::clip;
use crate::platform::now_ms;
use crate::runtime::str_arg;
use crate::runtime::{ActionSpec, CallResult, Runtime, err};
use crate::{platform::Os, proto::ErrorBody};

pub const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "server.modes",
        description: "Which server modes exist and their trust boundaries. Only personal (same OS user, owner-only socket) is supported",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "service.ssh_config",
        description: "Generate an sshd_config snippet for an opt-in SSH service: public-key only, loopback by default, named authorized_keys. Nothing is installed or started",
        scope: "admin",
        params: "{authorized_keys, port?, listen?, expose?, mode?:'persistent'|'ephemeral'}",
    },
    ActionSpec {
        name: "remote.fetch_open",
        description: "Fetch a remote file into a private local directory with the verified copy, and optionally open it with the system opener (explicit open:true and confirm:true, safe file types only). `origin` must be 'explicit' or 'user'; it is a label the calling client sets, which Seyal cannot verify, so a client that relays terminal output must not label it explicit",
        scope: "control",
        params: "{host_id, remote_path, origin, open?, confirm?}",
    },
    ActionSpec {
        name: "host.discover",
        description: "List candidate hosts from the tailnet (provider 'tailscale'). Read-only: nothing is added, trusted or installed; a missing tailscale is reported as an unsupported capability, not an empty list",
        scope: "read",
        params: "{provider?:'tailscale'}",
    },
    ActionSpec {
        name: "remote.open_url",
        description: "Make a remote http(s) URL on the remote's loopback reachable locally through a loopback-only forward on the host's control connection, and return the local URL. `origin` must be 'explicit' or 'user'; it is a label the calling client sets, which Seyal cannot verify, so a client that relays terminal output must not label it explicit. The URL is opened only with open:true and confirm:true",
        scope: "control",
        params: "{host_id, url, origin, open?, confirm?}",
    },
    ActionSpec {
        name: "clipboard.policy",
        description: "Show or set the clipboard policy: default and per-host read/write each deny|ask|allow",
        scope: "admin",
        params: "{set?:{default?:{read,write}, hosts?:{<host>:{read,write}}}}",
    },
    ActionSpec {
        name: "clipboard.request",
        description: "Ask to read or write the clipboard on behalf of a host. Terminal-escape (osc) origins can never read; writes follow the policy. 'ask' leaves a pending consent",
        scope: "input",
        params: "{host, direction:'read'|'write', origin:'osc'|'explicit', text?}",
    },
    ActionSpec {
        name: "clipboard.consent",
        description: "Answer a pending clipboard request",
        scope: "approve",
        params: "{id, allow}",
    },
    ActionSpec {
        name: "compose.attach",
        description: "Record a remote session or pane as part of this view, keeping its execution host: {host, kind:'session'|'pane', target, title?}",
        scope: "control",
        params: "{host, kind, target, title?}",
    },
    ActionSpec {
        name: "compose.list",
        description: "Composed items with host-qualified titles",
        scope: "read",
        params: "{}",
    },
    ActionSpec {
        name: "compose.detach",
        description: "Forget a composed item (the remote session is untouched)",
        scope: "control",
        params: "{id}",
    },
    ActionSpec {
        name: "compose.call",
        description: "Run an action on a composed item through its host (host.api); the result names the execution host",
        scope: "control",
        params: "{id, action, params?}",
    },
];

pub fn handles(m: &str) -> bool {
    SPECS.iter().any(|s| s.name == m)
}

const SAFE_OPEN: &[&str] = &[
    "txt", "md", "pdf", "png", "jpg", "jpeg", "gif", "json", "csv", "log",
];
const MAX_COMPOSE: usize = 64;
const MAX_PENDING: usize = 16;

#[derive(Serialize, Deserialize, Clone)]
pub struct Rw {
    pub read: String,
    pub write: String,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Policy {
    pub default: Rw,
    pub hosts: std::collections::BTreeMap<String, Rw>,
}
impl Default for Policy {
    fn default() -> Self {
        Policy {
            default: Rw {
                read: "deny".into(),
                write: "ask".into(),
            },
            hosts: Default::default(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Item {
    pub id: String,
    pub host: String,
    pub kind: String,
    pub target: String,
    pub title: String,
    pub at_ms: u64,
}

#[derive(Default)]
pub struct Live {
    pending: Vec<(String, String, String)>,
    seq: u64,
}

/// The program that opens a URL or file with the user's default application: macOS `open`,
/// Linux `xdg-open`; any other platform has none and reports `unsupported`.
fn opener(os: Os) -> Result<&'static str, ErrorBody> {
    match os {
        Os::Macos => Ok("open"),
        Os::Linux => Ok("xdg-open"),
        Os::Other => Err(err(
            "unsupported",
            "no default-application opener is known for this platform",
        )),
    }
}

pub(crate) fn call(rt: &Arc<Runtime>, m: &str, p: Value) -> Option<CallResult> {
    handles(m).then(|| dispatch(rt, m, p))
}

fn ok_rw(v: &Value) -> Option<Rw> {
    let f = |k: &str| {
        v[k].as_str()
            .filter(|s| matches!(*s, "deny" | "ask" | "allow"))
            .map(String::from)
    };
    Some(Rw {
        read: f("read")?,
        write: f("write")?,
    })
}

fn dispatch(rt: &Arc<Runtime>, m: &str, p: Value) -> CallResult {
    match m {
        "server.modes" => Ok(json!({"active": "per-user", "modes": {
            "per_user": {"supported": true, "boundary": "one daemon per OS user, each with its own state and an owner-only socket in a 0700 directory it owns; the peer uid must equal the daemon's uid, so another user's connection is refused and counted (core.info.server_mode.rejected_peers); scopes and tokens narrow per connection", "enforced_by": ["server::check_dir (directory owned by the user, no group/world write)", "server::peer_allowed (SO_PEERCRED / getpeereid)", "per-user state directory"]},
            "shared_account": {"supported": false, "reason": "several people on one account cannot be told apart; needs per-person credentials over an authenticated transport"},
            "multi_user_daemon": {"supported": false, "reason": "one daemon serving several OS users would need a login and an authenticated network transport, which does not exist; run one daemon per user instead"}},
            "note": "qualify each mode separately before offering it"})),
        "service.ssh_config" => {
            let keys = str_arg(&p, "authorized_keys")?;
            if !Path::new(keys).is_absolute() {
                return Err(err(
                    "invalid_params",
                    "authorized_keys must be an absolute path",
                ));
            }
            let text = std::fs::read_to_string(keys)
                .map_err(|_| err("not_found", "authorized_keys is not readable"))?;
            let valid = text
                .lines()
                .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
                .filter(|l| {
                    let kind = l.split_whitespace().next().unwrap_or("");
                    matches!(
                        kind,
                        "ssh-ed25519"
                            | "ssh-rsa"
                            | "ecdsa-sha2-nistp256"
                            | "ecdsa-sha2-nistp384"
                            | "ecdsa-sha2-nistp521"
                            | "sk-ssh-ed25519@openssh.com"
                            | "sk-ecdsa-sha2-nistp256@openssh.com"
                    )
                })
                .count();
            if valid == 0 {
                return Err(err(
                    "invalid_params",
                    "authorized_keys holds no public key; public-key authentication needs at least one",
                ));
            }
            {
                use std::os::unix::fs::MetadataExt;
                if std::fs::metadata(keys)
                    .map(|m| m.mode() & 0o022 != 0)
                    .unwrap_or(true)
                {
                    return Err(err(
                        "invalid_params",
                        "authorized_keys must not be group- or world-writable",
                    ));
                }
            }
            let listen = p["listen"].as_str().unwrap_or("127.0.0.1");
            let loopback = matches!(listen, "127.0.0.1" | "::1" | "localhost");
            if !loopback && p["expose"] != true {
                return Err(err(
                    "denied",
                    "a non-loopback listener is a public service; it needs expose:true and is your decision, not a default",
                ));
            }
            if !listen
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-'))
            {
                return Err(err("invalid_params", "listen is an address"));
            }
            let port = p["port"].as_u64().unwrap_or(2222);
            if !(1024..=65535).contains(&port) {
                return Err(err(
                    "invalid_params",
                    "port must be 1024-65535 (unprivileged)",
                ));
            }
            let mode = p["mode"].as_str().unwrap_or("persistent");
            if mode == "ephemeral" {
                return Err(err(
                    "unsupported",
                    "ephemeral login sessions are not offered: every login reaches the per-user daemon, whose sessions outlive the login (persistent)",
                ));
            }
            if mode != "persistent" {
                return Err(err("invalid_params", "mode is persistent"));
            }
            let user = std::env::var("USER").unwrap_or_default();
            let ctl = std::env::current_exe()
                .ok()
                .and_then(|e| e.parent().map(|d| d.join("seyalctl")))
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "seyalctl".into());
            let cfg = format!(
                "# generated by seyal-core; review it, then include it in a dedicated sshd instance. Not applied.\nPort {port}\nListenAddress {listen}\nPubkeyAuthentication yes\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nAuthenticationMethods publickey\nPermitRootLogin no\nPermitEmptyPasswords no\nX11Forwarding no\nAllowAgentForwarding no\n{}AuthorizedKeysFile {keys}\nPermitTTY yes\n# persistent: sessions live in the daemon and outlast the login\n# a login reaches the daemon with: {ctl}\n",
                if user.is_empty() {
                    String::new()
                } else {
                    format!("AllowUsers {user}\n")
                }
            );
            Ok(
                json!({"config": cfg, "public_keys": valid, "listener_started": false, "public_listener": !loopback, "mode": mode, "applied": false,
                "check_with": "sshd -t -f <file>", "note": "sessions are persistent: they live in the per-user daemon and outlast the login"}),
            )
        }
        "host.discover" => {
            if p["provider"].as_str().is_some_and(|x| x != "tailscale") {
                return Err(err("invalid_params", "provider is 'tailscale'"));
            }
            let prog = std::env::var("SEYAL_TAILSCALE")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "tailscale".into());
            let ran = run_bounded(
                &[&prog, "status", "--json"],
                None,
                std::time::Duration::from_secs(10),
                1 << 20,
            );
            match ran {
                None => Ok(
                    json!({"supported": false, "provider": "tailscale", "hosts": [],
                    "reason": "the tailscale command is not installed or not runnable"}),
                ),
                Some(r) if r.code != Some(0) => Ok(
                    json!({"supported": false, "provider": "tailscale", "hosts": [],
                    "reason": format!("tailscale status failed: {}", clip(r.out.trim(), 200))}),
                ),
                Some(r) => {
                    let hosts = crate::remote::discover::parse_tailscale(&r.out)
                        .map_err(|e| err("remote_failed", e))?;
                    Ok(
                        json!({"supported": true, "provider": "tailscale", "hosts": hosts,
                        "note": "candidates only; add a profile and run host.check, which validates the host key and login"}),
                    )
                }
            }
        }
        "remote.open_url" => {
            let host = str_arg(&p, "host_id")?;
            let url = str_arg(&p, "url")?;
            if !matches!(str_arg(&p, "origin")?, "explicit" | "user") {
                return Err(err(
                    "denied",
                    "only an explicit user request may forward or open a remote URL; text printed by a program is never a request",
                ));
            }
            let (scheme, rest) = url
                .split_once("://")
                .filter(|(s, _)| matches!(*s, "http" | "https"))
                .ok_or_else(|| {
                    err(
                        "invalid_params",
                        "only http:// and https:// URLs are forwarded",
                    )
                })?;
            if url.len() > 2048 || url.chars().any(|c| c.is_control() || c == ' ' || c == '\\') {
                return Err(err(
                    "invalid_params",
                    "url has control characters, spaces or backslashes",
                ));
            }
            let (authority, tail) = match rest.find(['/', '?', '#']) {
                Some(i) => (&rest[..i], &rest[i..]),
                None => (rest, ""),
            };
            let (h, port_text) = match authority.strip_prefix("[::1]") {
                Some(r) => ("::1", r),
                None => {
                    let end = authority.find(':').unwrap_or(authority.len());
                    (&authority[..end], &authority[end..])
                }
            };
            if !matches!(h, "localhost" | "127.0.0.1" | "::1") {
                return Err(err(
                    "denied",
                    "only URLs that point at the remote's own loopback are forwarded; anything else is reachable (or not) without us",
                ));
            }
            let port: u16 = match port_text.strip_prefix(':') {
                None if port_text.is_empty() => {
                    if scheme == "https" {
                        443
                    } else {
                        80
                    }
                }
                Some(d)
                    if !d.is_empty() && d.len() <= 5 && d.bytes().all(|c| c.is_ascii_digit()) =>
                {
                    d.parse()
                        .ok()
                        .filter(|p| *p != 0)
                        .ok_or_else(|| err("invalid_params", "url has a bad port"))?
                }
                _ => return Err(err("invalid_params", "url has a bad port or userinfo")),
            };
            let lp = std::net::TcpListener::bind(("127.0.0.1", 0))
                .and_then(|l| l.local_addr())
                .map_err(|e| err("io", e.to_string()))?
                .port();
            let f = rt.call(
                "forward.open",
                json!({"host_id": host, "direction": "local", "listen_port": lp, "target_port": port, "target_host": if h == "::1" { "::1" } else { "127.0.0.1" }}),
            )?;
            let local_url = format!("{scheme}://127.0.0.1:{lp}{tail}");
            let mut out = json!({"local_url": local_url, "forward": f, "opened": false, "origin": "explicit"});
            if p["open"] == true {
                if p["confirm"] != true {
                    return Err(err("confirm_required", "opening needs confirm:true"));
                }
                let opener = opener(Os::current())?;
                let ran = run_bounded(
                    &[opener, &local_url],
                    None,
                    std::time::Duration::from_secs(10),
                    4096,
                );
                out["opened"] = json!(ran.as_ref().is_some_and(|r| r.code == Some(0)));
            }
            Ok(out)
        }
        "remote.fetch_open" => {
            let host = str_arg(&p, "host_id")?;
            let rp = str_arg(&p, "remote_path")?;
            let origin = str_arg(&p, "origin")?;
            if !matches!(origin, "explicit" | "user") {
                return Err(err(
                    "denied",
                    "only an explicit user request may fetch or open a remote file; text printed by a program is never a request",
                ));
            }
            if !rp.starts_with('/')
                || rp.contains(['\0', '\n'])
                || rp.len() > 1024
                || rp.split('/').any(|s| s == "..")
            {
                return Err(err(
                    "invalid_params",
                    "remote_path must be absolute without '..'",
                ));
            }
            let dir = rt
                .st
                .dir
                .as_ref()
                .map(|d| d.join("more").join("fetched"))
                .ok_or_else(|| err("unsupported", "no state directory"))?;
            let name: String = Path::new(rp)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
                .collect();
            let local = dir.join(format!(
                "{}-{}",
                &crate::platform::now_ms().to_string()[6..],
                if name.is_empty() { "file".into() } else { name }
            ));
            std::fs::create_dir_all(&dir).map_err(|e| err("io", e.to_string()))?;
            let r = rt.call("host.copy_from", json!({"host_id": host, "remote_path": rp, "local_path": local, "max_bytes": 64 * 1024 * 1024}))?;
            let mut out = json!({"local_path": local, "copy": r, "opened": false, "executed": false, "origin": origin});
            if p["open"] == true {
                let ext = local
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if p["confirm"] != true {
                    return Err(err("confirm_required", "opening needs confirm:true"));
                }
                if !SAFE_OPEN.contains(&ext.as_str()) {
                    out["open_refused"] = json!(format!(
                        "only {} files are opened; others stay on disk",
                        SAFE_OPEN.join(", ")
                    ));
                    return Ok(out);
                }
                let opener = opener(Os::current())?;
                let ran = run_bounded(
                    &[opener, &local.display().to_string()],
                    None,
                    std::time::Duration::from_secs(10),
                    4096,
                );
                out["opened"] = json!(ran.as_ref().is_some_and(|r| r.code == Some(0)));
                out["opener"] = json!(opener);
            }
            Ok(out)
        }
        "clipboard.policy" => {
            if p["set"].is_object() {
                let mut g = rt.more.core.edit()?;
                if !p["set"]["default"].is_null() {
                    g.clipboard.default = ok_rw(&p["set"]["default"]).ok_or_else(|| {
                        err(
                            "invalid_params",
                            "default needs read and write: deny|ask|allow",
                        )
                    })?;
                }
                if let Some(h) = p["set"]["hosts"].as_object() {
                    for (k, v) in h {
                        g.clipboard.hosts.insert(
                            clip(k, 128),
                            ok_rw(v).ok_or_else(|| {
                                err(
                                    "invalid_params",
                                    "each host needs read and write: deny|ask|allow",
                                )
                            })?,
                        );
                    }
                }
                drop(g);
                rt.more.core.commit()?;
            }
            Ok(json!(rt.more.core.d.locked().clipboard))
        }
        "clipboard.request" => {
            let host = str_arg(&p, "host")?.to_string();
            let (dir, origin) = (str_arg(&p, "direction")?, str_arg(&p, "origin")?);
            if !matches!(dir, "read" | "write") || !matches!(origin, "osc" | "explicit") {
                return Err(err(
                    "invalid_params",
                    "direction read|write; origin osc|explicit",
                ));
            }
            let caller = access::current();
            if !access::clipboard_allowed(&caller, dir) {
                return Err(err(
                    "denied",
                    format!(
                        "clipboard {dir} is off for this grant; a person enables it when issuing the grant (token.issue clipboard)"
                    ),
                ));
            }
            let rule = {
                let g = rt.more.core.d.locked();
                let rw = g
                    .clipboard
                    .hosts
                    .get(&host)
                    .unwrap_or(&g.clipboard.default)
                    .clone();
                if dir == "read" { rw.read } else { rw.write }
            };
            if dir == "read" {
                if origin == "osc" {
                    return Ok(
                        json!({"decision": "deny", "reason": "a terminal escape sequence can never read the clipboard", "host": host}),
                    );
                }
                return Ok(match rule.as_str() {
                    "allow" => {
                        // A granted caller never receives credentials from the clipboard.
                        let text = rt.st.clipboard.locked().clone();
                        let shown = if caller.is_grant() {
                            text.as_deref().map(|t| rt.redact_text(t))
                        } else {
                            text.clone()
                        };
                        json!({"decision": "allow", "text": shown, "redacted": shown != text, "host": host, "source": "the last text recorded by clipboard.write"})
                    }
                    _ => {
                        json!({"decision": "deny", "reason": format!("policy for {host}: read is {rule}"), "host": host})
                    }
                });
            }
            let text = clip(p["text"].as_str().unwrap_or(""), 64 * 1024);
            match rule.as_str() {
                "allow" => {
                    // The host policy was decided above; the write itself still checks the grant.
                    rt.clipboard_apply(&text, false, None)?;
                    Ok(json!({"decision": "allow", "written": true, "host": host}))
                }
                "ask" => {
                    let mut g = rt.more.rlive.locked();
                    if g.pending.len() >= MAX_PENDING {
                        g.pending.remove(0);
                    }
                    g.seq += 1;
                    let id = format!("cb{}", g.seq);
                    g.pending.push((id.clone(), host.clone(), text.clone()));
                    drop(g);
                    rt.emit(
                        "clipboard.consent_needed",
                        json!({"id": id, "host": host, "bytes": text.len()}),
                    );
                    Ok(
                        json!({"decision": "ask", "id": id, "host": host, "bytes": text.len(), "note": "nothing is written until clipboard.consent allows it"}),
                    )
                }
                _ => Ok(
                    json!({"decision": "deny", "reason": format!("policy for {host}: write is deny"), "host": host}),
                ),
            }
        }
        "clipboard.consent" => {
            let id = str_arg(&p, "id")?;
            let item = {
                let mut g = rt.more.rlive.locked();
                let i = g
                    .pending
                    .iter()
                    .position(|x| x.0 == id)
                    .ok_or_else(|| err("not_found", "no such pending request"))?;
                g.pending.remove(i)
            };
            if p["allow"] == true {
                rt.clipboard_apply(&item.2, false, None)?;
                Ok(json!({"decision": "allowed", "written": true, "host": item.1}))
            } else {
                Ok(json!({"decision": "denied", "written": false, "host": item.1}))
            }
        }
        "compose.attach" => {
            let (host, kind, target) = (
                str_arg(&p, "host")?,
                str_arg(&p, "kind")?,
                str_arg(&p, "target")?,
            );
            if !matches!(kind, "session" | "pane") || host.len() > 128 || target.len() > 64 {
                return Err(err(
                    "invalid_params",
                    "kind is session|pane; host and target are short names",
                ));
            }
            let mut g = rt.more.remote.edit()?;
            if g.items.len() >= MAX_COMPOSE {
                return Err(err("limit", "too many composed items"));
            }
            g.next += 1;
            let it = Item {
                id: format!("c{}", g.next),
                host: host.into(),
                kind: kind.into(),
                target: target.into(),
                title: clip(p["title"].as_str().unwrap_or(target), 80),
                at_ms: now_ms(),
            };
            let v = view(&it);
            g.items.push(it);
            drop(g);
            rt.more.remote.commit()?;
            Ok(v)
        }
        "compose.list" => Ok(json!(
            rt.more
                .remote
                .d
                .locked()
                .items
                .iter()
                .map(view)
                .collect::<Vec<_>>()
        )),
        "compose.detach" => {
            let id = str_arg(&p, "id")?;
            let mut g = rt.more.remote.edit()?;
            let n = g.items.len();
            g.items.retain(|i| i.id != id);
            if n == g.items.len() {
                return Err(err("not_found", "no such item"));
            }
            drop(g);
            rt.more.remote.commit()?;
            Ok(json!({"detached": id, "remote_untouched": true}))
        }
        "compose.call" => {
            let it = rt
                .more
                .remote
                .d
                .locked()
                .items
                .iter()
                .find(|i| i.id == str_arg(&p, "id").unwrap_or(""))
                .cloned()
                .ok_or_else(|| err("not_found", "no such item"))?;
            let mut params = if p["params"].is_null() {
                json!({})
            } else {
                p["params"].clone()
            };
            if let Some(o) = params.as_object_mut() {
                o.insert(
                    if it.kind == "pane" { "pane" } else { "session" }.into(),
                    json!(it.target),
                );
            }
            let r = rt.call(
                "host.api",
                json!({"host_id": it.host, "method": str_arg(&p, "action")?, "params": params}),
            )?;
            Ok(json!({"execution_host": it.host, "item": it.id, "title": title(&it), "result": r}))
        }
        other => Err(err("unknown_method", other.to_string())),
    }
}

fn title(i: &Item) -> String {
    format!("{} \u{2014} {}", i.host, i.title)
}

fn view(i: &Item) -> Value {
    json!({"id": i.id, "execution_host": i.host, "kind": i.kind, "target": i.target, "title": title(i), "attached_ms": i.at_ms})
}

#[cfg(test)]
mod platform_tests {
    use super::*;

    #[test]
    fn the_default_application_opener_is_explicit_per_platform() {
        assert_eq!(opener(Os::Macos), Ok("open"));
        assert_eq!(opener(Os::Linux), Ok("xdg-open"));
        assert_eq!(opener(Os::Other).unwrap_err().code, "unsupported");
        #[cfg(target_os = "macos")]
        assert_eq!(opener(Os::current()), Ok("open"));
    }
}
