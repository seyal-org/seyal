//! The remote execution actions: `remote.exec`, `remote.read_file`, `remote.write_file` and
//! `remote.session`. They moved here from the central dispatch so only the Remote pack serves them.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::runtime::{CallResult, Runtime, err, params};

impl Runtime {
    /// `remote.*` with its one record of remote activity (`remote::audit`).
    pub(crate) fn remote_call(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        if !crate::remote::audit::recorded(method) {
            return self.remote_call_inner(method, p);
        }
        let r = self.remote_call_inner(method, p.clone());
        self.audit_remote(method, &p, None, &r);
        r
    }

    fn remote_call_inner(self: &Arc<Self>, method: &str, p: Value) -> CallResult {
        #[derive(Deserialize)]
        struct Rm {
            host: String,
            command: Option<String>,
            path: Option<String>,
            text: Option<String>,
            timeout_ms: Option<u64>,
            cols: Option<u16>,
            rows: Option<u16>,
        }
        let raw = p.clone();
        let a: Rm = params(p)?;
        let t = crate::pool::wait(a.timeout_ms, 30_000);
        let need = |v: &Option<String>, n: &str| {
            v.clone()
                .ok_or_else(|| err("invalid_params", format!("missing {n}")))
        };
        let fail = |e: String| err("remote_failed", e);
        match method {
            "remote.exec" => {
                let command = need(&a.command, "command")?;
                self.check_remote_host(&a.host)?;
                // Once per idempotency key (like host.exec): a link that drops or times out leaves
                // the outcome uncertain and the command is not repeated.
                let digest =
                    crate::remote::op_digest(&format!("remote.exec\0{}", a.host), &command);
                // census: remote.exec
                let (o, key) = self.run_keyed(&a.host, &raw, digest, || {
                    crate::remote::settle_ssh(crate::remote::exec(&a.host, &command, t))
                })?;
                Ok(
                    json!({"status": o.status, "stdout": String::from_utf8_lossy(&o.stdout), "stderr": o.stderr, "operation_key": key}),
                )
            }
            "remote.read_file" => {
                // census: remote.read_file
                let b =
                    crate::remote::read_file(&a.host, &need(&a.path, "path")?, t).map_err(fail)?;
                if b.len() > crate::remote::READ_FILE_REPLY_MAX {
                    return Err(err(
                        "too_large",
                        "the file is over 1 MiB; read part of it with remote.exec (head, tail, dd)",
                    ));
                }
                Ok(
                    json!({"text": String::from_utf8(b).map_err(|_| err("remote_failed", "file is not valid utf-8"))?}),
                )
            }
            "remote.write_file" => {
                let path = need(&a.path, "path")?;
                let text = need(&a.text, "text")?;
                self.check_remote_host(&a.host)?;
                let digest = crate::remote::op_digest(
                    &format!("remote.write_file\0{}\0{}", a.host, path),
                    &crate::work::sha256_hex(text.as_bytes()),
                );
                // census: remote.write_file
                self.run_keyed(&a.host, &raw, digest, || {
                    let o = crate::remote::settle_ssh(crate::remote::write_file_run(
                        &a.host,
                        &path,
                        text.as_bytes(),
                        t,
                    ))?;
                    if o.status == Some(0) {
                        return Ok(());
                    }
                    // The remote shell answered and the chain stopped: the target was not replaced.
                    Err(crate::remote::KeyedErr::Forget(fail(
                        if o.stderr.is_empty() {
                            "write failed".into()
                        } else {
                            o.stderr
                        },
                    )))
                })?;
                Ok(Value::Null)
            }
            "remote.session" => {
                // census: remote.session
                let argv = crate::remote::session_argv(&a.host).map_err(fail)?;
                let session = self.new_session_on_host(&argv, a.cols, a.rows, &a.host)?;
                Ok(json!({"session": session}))
            }
            other => Err(err("unknown_method", format!("no action {other}"))),
        }
    }
}
