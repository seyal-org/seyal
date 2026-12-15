//! Shared helpers: time, text limits, redaction, hashing, base64 and id validation.

use super::*;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn text(what: &str, s: &str, max: usize) -> R<()> {
    if s.trim().is_empty() {
        return fail("invalid_params", format!("{what} must not be empty"));
    }
    if s.len() > max {
        return fail("invalid_params", format!("{what} exceeds {max} bytes"));
    }
    Ok(())
}

// ---------------------------------------------------------------- redaction

const SECRET_WORDS: [&str; 6] = [
    "token",
    "secret",
    "password",
    "authorization",
    "api_key",
    "apikey",
];
const MAX_REDACT_DEPTH: usize = 8;
const MAX_STR: usize = 4096;

pub(crate) fn secret_key(k: &str) -> bool {
    let k = k.to_ascii_lowercase().replace('-', "_");
    SECRET_WORDS.iter().any(|w| k.contains(w))
}

pub(crate) fn clip(s: &str) -> String {
    if s.len() <= MAX_STR {
        return s.to_string();
    }
    let mut n = MAX_STR;
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    format!("{}…[truncated]", &s[..n])
}

/// `--token=abc` / `password:abc` inside one string.
pub(super) fn redact_str(s: &str) -> String {
    for sep in ['=', ':'] {
        if let Some((k, _)) = s.split_once(sep)
            && secret_key(k.trim_start_matches('-'))
            && !k.contains(' ')
        {
            return format!("{k}{sep}[redacted]");
        }
    }
    clip(s)
}

/// Copy of `v` with secret-named values replaced; also masks the argument after a bare
/// `--token`-style flag. Depth and string size are bounded.
pub fn redact(v: &Value) -> Value {
    fn go(v: &Value, depth: usize) -> Value {
        if depth > MAX_REDACT_DEPTH {
            return json!("[truncated]");
        }
        match v {
            Value::Object(m) => Value::Object(
                m.iter()
                    .map(|(k, x)| {
                        let nv = if secret_key(k) {
                            json!("[redacted]")
                        } else {
                            go(x, depth + 1)
                        };
                        (k.clone(), nv)
                    })
                    .collect(),
            ),
            Value::Array(a) => {
                let mut out = Vec::with_capacity(a.len().min(256));
                let mut mask_next = false;
                for x in a.iter().take(256) {
                    if mask_next && x.is_string() {
                        out.push(json!("[redacted]"));
                        mask_next = false;
                        continue;
                    }
                    mask_next = x.as_str().is_some_and(|s| {
                        s.starts_with('-')
                            && !s.contains('=')
                            && secret_key(s.trim_start_matches('-'))
                    });
                    out.push(go(x, depth + 1));
                }
                Value::Array(out)
            }
            Value::String(s) => json!(redact_str(s)),
            other => other.clone(),
        }
    }
    go(v, 0)
}

// ------------------------------------------------------------ hashing, base64

pub fn sha256_hex(b: &[u8]) -> String {
    hex(&Sha256::digest(b))
}

pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Hashes an already-open regular file (opened by the caller, e.g. race-resistantly inside a root).
pub fn hash_open(mut f: std::fs::File) -> R<(String, u64)> {
    let meta = f.metadata().map_err(|e| WorkErr {
        code: "io_failed",
        msg: e.to_string(),
    })?;
    if !meta.is_file() {
        return fail("invalid_params", "path is not a regular file");
    }
    if meta.len() > MAX_HASH_FILE {
        return fail("invalid_params", "file too large to register");
    }
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut n = 0u64;
    loop {
        let k = f.read(&mut buf).map_err(|e| WorkErr {
            code: "io_failed",
            msg: e.to_string(),
        })?;
        if k == 0 {
            break;
        }
        n += k as u64;
        if n > MAX_HASH_FILE {
            return fail("invalid_params", "file too large to register");
        }
        h.update(&buf[..k]);
    }
    Ok((hex(&h.finalize()), n))
}

/// Streams a file through SHA-256. Returns (hash, size).
pub fn hash_file(path: &Path) -> R<(String, u64)> {
    let meta = std::fs::metadata(path).map_err(|e| WorkErr {
        code: "not_found",
        msg: format!("{}: {e}", path.display()),
    })?;
    if !meta.is_file() {
        return fail("invalid_params", "path is not a regular file");
    }
    if meta.len() > MAX_HASH_FILE {
        return fail("invalid_params", "file too large to register");
    }
    let mut f = std::fs::File::open(path).map_err(|e| WorkErr {
        code: "io_failed",
        msg: e.to_string(),
    })?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut n = 0u64;
    loop {
        let k = f.read(&mut buf).map_err(|e| WorkErr {
            code: "io_failed",
            msg: e.to_string(),
        })?;
        if k == 0 {
            break;
        }
        n += k as u64;
        if n > MAX_HASH_FILE {
            return fail("invalid_params", "file too large to register");
        }
        h.update(&buf[..k]);
    }
    Ok((hex(&h.finalize()), n))
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_encode(d: &[u8]) -> String {
    let mut o = String::with_capacity(d.len().div_ceil(3) * 4);
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        o.push(B64[(n >> 18) as usize & 63] as char);
        o.push(B64[(n >> 12) as usize & 63] as char);
        o.push(if c.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        o.push(if c.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    o
}

pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim_end_matches('=').as_bytes();
    if s.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &c in s {
        let v = B64.iter().position(|&x| x == c)? as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

pub fn guess_media_type(path: &str) -> &'static str {
    match path
        .rsplit('.')
        .next()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("txt" | "log" | "md") => "text/plain",
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("diff" | "patch") => "text/x-diff",
        Some("html") => "text/html",
        Some("pdf") => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// A change reference is data, never a command or option: a hex commit id or a conservative
/// ref name (no leading `-`, no `..`, no spaces or control characters).
pub(super) fn valid_change_ref(v: &str) -> bool {
    if (7..=64).contains(&v.len()) && v.bytes().all(|c| c.is_ascii_hexdigit()) {
        return true;
    }
    v.len() <= 200
        && !v.starts_with('-')
        && !v.starts_with('/')
        && !v.contains("..")
        && !v.ends_with('/')
        && v.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'/' | b'.' | b'_' | b'-'))
}

pub(super) fn valid_hash(h: &str) -> bool {
    h.len() == 64
        && h.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
