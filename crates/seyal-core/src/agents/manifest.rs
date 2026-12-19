//! Data-driven detection manifest (AGT-015/016/017) plus launch presets (AGT-035).
//!
//! A manifest is plain JSON, versioned, loaded from a file or inline text, and merged over the
//! built-in one per kind. A malformed or invalid manifest never replaces the active one. Rules
//! match case-insensitive substrings in the tail of the screen; everything they produce is
//! `inferred`, never a fact about the agent's own intent.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{now_ms, sha_hex};

const MAX_KINDS: usize = 64;
const MAX_RULES: usize = 64;
const MAX_STR: usize = 256;
const MAX_ARGV: usize = 16;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    /// blocked | working | idle
    pub state: String,
    /// Every string must appear (lower-case compare) in the tail.
    pub contains: Vec<String>,
    #[serde(default = "tail_default")]
    pub tail: usize,
    #[serde(default = "conf_default")]
    pub confidence: String,
    /// Keys that answer a blocked prompt: only used by an explicit `agent.answer`.
    #[serde(default)]
    pub approve_keys: Vec<String>,
    #[serde(default)]
    pub deny_keys: Vec<String>,
}
fn tail_default() -> usize {
    25
}
fn conf_default() -> String {
    "medium".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Perm {
    pub name: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Lowers or removes approval prompts. Needs explicit confirmation to select.
    #[serde(default)]
    pub weakens: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct KindManifest {
    /// Process basenames that identify this agent in the process tree.
    #[serde(default)]
    pub process_names: Vec<String>,
    /// Any of these on screen supports the process-name match.
    #[serde(default)]
    pub identify: Vec<String>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// Supported adapter for queued replies while busy.
    #[serde(default)]
    pub queue: bool,
    #[serde(default)]
    pub command: Vec<String>,
    /// Launch argv prefix that resumes a provider conversation; the conversation id is appended
    /// as the last argument. Empty means this kind has no verified resume form (never guessed).
    #[serde(default)]
    pub resume: Vec<String>,
    /// Arguments (after the program) that list this agent's registered MCP servers. Empty means
    /// Seyal does not register itself with this kind.
    #[serde(default)]
    pub mcp_list: Vec<String>,
    /// Arguments (after the program) that register an MCP server; `{name}` is the server name and
    /// the last argument separates the server's own command, which is appended.
    #[serde(default)]
    pub mcp_add: Vec<String>,
    /// Keep this kind out of `agent.presets` (it only has a launch command, no preset options).
    #[serde(default)]
    pub hide_presets: bool,
    /// Position in listings such as `integration.inventory`; 0 sorts last, ties by name.
    #[serde(default)]
    pub order: u32,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub efforts: Vec<String>,
    #[serde(default)]
    pub model_args: Vec<String>,
    #[serde(default)]
    pub effort_args: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<Perm>,
    #[serde(default)]
    pub default_permission: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    #[serde(default)]
    pub kinds: HashMap<String, KindManifest>,
    #[serde(default)]
    pub wrappers: Vec<String>,
}

fn r(id: &str, state: &str, contains: &[&str], approve: &[&str], deny: &[&str]) -> Rule {
    Rule {
        id: id.into(),
        state: state.into(),
        contains: contains.iter().map(|s| s.to_string()).collect(),
        tail: 25,
        confidence: if state == "blocked" { "high" } else { "medium" }.into(),
        approve_keys: approve.iter().map(|s| s.to_string()).collect(),
        deny_keys: deny.iter().map(|s| s.to_string()).collect(),
    }
}

fn perm(name: &str, args: &[&str], weakens: bool) -> Perm {
    Perm {
        name: name.into(),
        args: args.iter().map(|s| s.to_string()).collect(),
        weakens,
    }
}

impl Manifest {
    pub fn builtin() -> Manifest {
        let generic = KindManifest {
            rules: vec![
                r(
                    "yn-prompt",
                    "blocked",
                    &["(y/n)"],
                    &["y", "Enter"],
                    &["n", "Enter"],
                ),
                r(
                    "yn-prompt-brackets",
                    "blocked",
                    &["[y/n]"],
                    &["y", "Enter"],
                    &["n", "Enter"],
                ),
                r(
                    "do-you-want",
                    "blocked",
                    &["do you want to"],
                    &["Enter"],
                    &["Escape"],
                ),
                r(
                    "allow-this",
                    "blocked",
                    &["allow this"],
                    &["Enter"],
                    &["Escape"],
                ),
                r("approve", "blocked", &["approve"], &["Enter"], &["Escape"]),
                r(
                    "confirm",
                    "blocked",
                    &["press enter to confirm"],
                    &["Enter"],
                    &["Escape"],
                ),
                r(
                    "dont-ask-again",
                    "blocked",
                    &["yes, and don't ask again"],
                    &["Enter"],
                    &["Escape"],
                ),
                // Not the bare word: a recorded idle screen lists a "/permissions" command.
                r(
                    "permission",
                    "blocked",
                    &["permission to"],
                    &["Enter"],
                    &["Escape"],
                ),
                r(
                    "requires-permission",
                    "blocked",
                    &["requires permission"],
                    &["Enter"],
                    &["Escape"],
                ),
                r("esc-interrupt", "working", &["esc to interrupt"], &[], &[]),
                r(
                    "ctrlc-interrupt",
                    "working",
                    &["ctrl+c to interrupt"],
                    &[],
                    &[],
                ),
                r(
                    "ctrlc-interrupt-dash",
                    "working",
                    &["ctrl-c to interrupt"],
                    &[],
                    &[],
                ),
                r("esc-cancel", "working", &["press esc to cancel"], &[], &[]),
                r("working-paren", "working", &["working ("], &[], &[]),
                r("thinking", "working", &["thinking"], &[], &[]),
            ],
            ..Default::default()
        };
        let claude = KindManifest {
            process_names: vec!["claude".into()],
            identify: vec!["claude".into()],
            queue: true,
            // From a recorded first screen: the folder trust dialog preselects "No, exit", so
            // Enter must never be sent for a person; no approve keys, answer it natively.
            rules: vec![r(
                "trust-folder",
                "blocked",
                &["quick safety check", "enter to confirm"],
                &[],
                &["Escape"],
            )],
            command: vec!["claude".into()],
            resume: vec!["claude".into(), "--resume".into()],
            mcp_list: ["mcp", "list"].map(String::from).to_vec(),
            mcp_add: ["mcp", "add", "--scope", "user", "{name}", "--"]
                .map(String::from)
                .to_vec(),
            order: 1,
            model_args: vec!["--model".into(), "{}".into()],
            permissions: vec![
                perm("default", &[], false),
                perm("plan", &["--permission-mode", "plan"], false),
                perm("accept-edits", &["--permission-mode", "acceptEdits"], true),
                perm("bypass", &["--dangerously-skip-permissions"], true),
            ],
            default_permission: Some("default".into()),
            ..Default::default()
        };
        let codex = KindManifest {
            process_names: vec!["codex".into()],
            identify: vec!["codex".into()],
            queue: true,
            command: vec!["codex".into()],
            resume: vec!["codex".into(), "resume".into()],
            mcp_list: ["mcp", "list"].map(String::from).to_vec(),
            mcp_add: ["mcp", "add", "{name}", "--"].map(String::from).to_vec(),
            order: 2,
            model_args: vec!["--model".into(), "{}".into()],
            effort_args: vec!["-c".into(), "model_reasoning_effort={}".into()],
            efforts: vec!["low".into(), "medium".into(), "high".into()],
            permissions: vec![
                perm("read-only", &["--sandbox", "read-only"], false),
                perm("workspace-write", &["--sandbox", "workspace-write"], false),
                perm("full-access", &["--sandbox", "danger-full-access"], true),
            ],
            default_permission: Some("workspace-write".into()),
            ..Default::default()
        };
        let mut kinds = HashMap::new();
        // Launch-only kinds: a command and nothing more is claimed for them. No preset options,
        // no resume form, until each is exercised.
        for (i, k) in ["gemini", "opencode", "amp", "pi", "droid", "copilot"]
            .into_iter()
            .enumerate()
        {
            kinds.insert(
                k.to_string(),
                KindManifest {
                    command: vec![k.into()],
                    hide_presets: true,
                    order: 3 + i as u32,
                    ..Default::default()
                },
            );
        }
        kinds.insert("generic".to_string(), generic);
        kinds.insert("claude".to_string(), claude);
        kinds.insert("codex".to_string(), codex);
        let wrappers = vec![
            "docker".into(),
            "podman".into(),
            "ssh".into(),
            "sandbox-exec".into(),
            "bwrap".into(),
            "firejail".into(),
            "nix".into(),
            "limactl".into(),
            "lima".into(),
            "multipass".into(),
            "devcontainer".into(),
            "kubectl".into(),
            "nsenter".into(),
            "chroot".into(),
            "colima".into(),
            "orbctl".into(),
        ];
        Manifest {
            version: 1,
            kinds,
            wrappers,
        }
    }

    /// Validates a parsed manifest (sizes, states, shapes).
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!("unsupported manifest version {}", self.version));
        }
        if self.kinds.len() > MAX_KINDS {
            return Err("too many kinds".into());
        }
        let s = |x: &str, what: &str| {
            if x.len() > MAX_STR || x.chars().any(|c| c.is_control()) {
                Err(format!("bad {what}"))
            } else {
                Ok(())
            }
        };
        for wrapper in &self.wrappers {
            s(wrapper, "wrapper")?;
        }
        for (k, m) in &self.kinds {
            if !crate::agent::valid_name(k) {
                return Err(format!("bad kind name {k}"));
            }
            if m.rules.len() > MAX_RULES {
                return Err(format!("{k}: too many rules"));
            }
            for x in m
                .process_names
                .iter()
                .chain(&m.identify)
                .chain(&m.command)
                .chain(&m.resume)
                .chain(&m.mcp_list)
                .chain(&m.mcp_add)
            {
                s(x, "string")?;
            }
            if m.command.len() > MAX_ARGV
                || m.resume.len() > MAX_ARGV
                || m.mcp_list.len() > MAX_ARGV
                || m.mcp_add.len() > MAX_ARGV
            {
                return Err(format!(
                    "{k}: command, resume and mcp arguments take at most {MAX_ARGV} each"
                ));
            }
            if !m.mcp_add.is_empty() && (m.command.is_empty() || m.mcp_list.is_empty()) {
                return Err(format!("{k}: mcp_add needs a command and mcp_list"));
            }
            if m.resume.iter().any(|a| a.contains("{}")) {
                return Err(format!(
                    "{k}: resume is a prefix; the id is appended, no {{}}"
                ));
            }
            for rule in &m.rules {
                s(&rule.id, "rule id")?;
                if !matches!(rule.state.as_str(), "blocked" | "working" | "idle") {
                    return Err(format!(
                        "{k}/{}: state must be blocked|working|idle",
                        rule.id
                    ));
                }
                if rule.contains.is_empty() || rule.contains.iter().any(|c| c.is_empty()) {
                    return Err(format!("{k}/{}: contains must be non-empty", rule.id));
                }
                if rule.tail == 0 || rule.tail > 200 {
                    return Err(format!("{k}/{}: tail must be 1..=200", rule.id));
                }
                for c in rule
                    .contains
                    .iter()
                    .chain(&rule.approve_keys)
                    .chain(&rule.deny_keys)
                {
                    s(c, "rule string")?;
                }
                if rule.approve_keys.len() > 8 || rule.deny_keys.len() > 8 {
                    return Err(format!("{k}/{}: too many keys", rule.id));
                }
            }
            for p in &m.permissions {
                s(&p.name, "permission")?;
                for a in &p.args {
                    s(a, "permission arg")?;
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct Loaded {
    pub manifest: Manifest,
    pub source: String,
    pub sha256: String,
    pub loaded_ms: u64,
}

pub struct Store {
    pub active: Loaded,
    pub history: Vec<Loaded>,
}

impl Default for Store {
    fn default() -> Self {
        let m = Manifest::builtin();
        let sha = sha_hex(&[&serde_json::to_string(&m).unwrap_or_default()]);
        Store {
            active: Loaded {
                manifest: m,
                source: "builtin".into(),
                sha256: sha,
                loaded_ms: now_ms(),
            },
            history: vec![],
        }
    }
}

/// True when the two entries launch differently.
fn exec_differs(a: &KindManifest, b: &KindManifest) -> bool {
    let perms = |k: &KindManifest| -> Vec<(String, Vec<String>)> {
        k.permissions
            .iter()
            .map(|p| (p.name.clone(), p.args.clone()))
            .collect()
    };
    a.command != b.command
        || a.resume != b.resume
        || a.model_args != b.model_args
        || a.effort_args != b.effort_args
        || a.mcp_list != b.mcp_list
        || a.mcp_add != b.mcp_add
        || perms(a) != perms(b)
}

impl Store {
    /// Kinds already in the active manifest whose incoming entry would change what a launch
    /// executes (command, resume form, model/effort/permission arguments). Rule-only changes do
    /// not count: they only affect how a screen is read. A manifest that does not parse yields no
    /// names here; `load` reports that error itself.
    pub fn exec_changes(&self, text: &str) -> Vec<String> {
        let Ok(incoming) = serde_json::from_str::<Manifest>(text) else {
            return Vec::new();
        };
        let mut out: Vec<String> = incoming
            .kinds
            .iter()
            .filter(|(k, new)| {
                self.active
                    .manifest
                    .kinds
                    .get(*k)
                    .is_some_and(|old| exec_differs(old, new))
            })
            .map(|(k, _)| k.clone())
            .collect();
        out.sort();
        out
    }

    /// Merges `text` over the active manifest (per kind) and activates it if valid.
    pub fn load(
        &mut self,
        text: &str,
        source: &str,
        expect_sha: Option<&str>,
    ) -> Result<(), String> {
        // Plain SHA-256 of the manifest bytes, so anyone can pin it with `shasum -a 256`.
        let sha = crate::work::sha256_hex(text.as_bytes());
        if let Some(e) = expect_sha
            && !e.eq_ignore_ascii_case(&sha)
        {
            return Err(format!("sha256 mismatch: expected {e}, got {sha}"));
        }
        if text.len() > 256 * 1024 {
            return Err("manifest too large".into());
        }
        let incoming: Manifest =
            serde_json::from_str(text).map_err(|e| format!("malformed manifest: {e}"))?;
        incoming.validate()?;
        let mut merged = self.active.manifest.clone();
        for (k, v) in incoming.kinds {
            merged.kinds.insert(k, v);
        }
        if !incoming.wrappers.is_empty() {
            let mut all_wrappers = merged.wrappers.clone();
            all_wrappers.extend(incoming.wrappers);
            all_wrappers.sort();
            all_wrappers.dedup();
            merged.wrappers = all_wrappers;
        }
        merged.validate()?;
        let old = std::mem::replace(
            &mut self.active,
            Loaded {
                manifest: merged,
                source: source.into(),
                sha256: sha,
                loaded_ms: now_ms(),
            },
        );
        self.history.push(old);
        if self.history.len() > 8 {
            self.history.remove(0);
        }
        Ok(())
    }

    pub fn rollback(&mut self) -> Result<(), String> {
        self.active = self.history.pop().ok_or("nothing to roll back to")?;
        Ok(())
    }

    pub fn active_info(&self) -> Value {
        let mut kinds: Vec<String> = self.active.manifest.kinds.keys().cloned().collect();
        kinds.sort();
        json!({"source": self.active.source, "sha256": self.active.sha256, "version": self.active.manifest.version,
            "loaded_ms": self.active.loaded_ms, "kinds": kinds, "rollback_depth": self.history.len()})
    }
}

pub struct Detection {
    pub state: &'static str,
    pub rule: Option<Rule>,
    pub scope: &'static str,
    pub evidence: Vec<String>,
    pub fingerprint: String,
}

/// Replaces secret-looking words so evidence and reads do not leak them.
pub fn redact(s: &str) -> (String, usize) {
    const KEYS: &[&str] = &[
        "password",
        "passwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "authorization",
    ];
    let mut n = 0;
    let mut out = String::new();
    for (i, line) in s.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let mut first = true;
        for w in line.split(' ') {
            if !first {
                out.push(' ');
            }
            first = false;
            let t = w.trim_matches(|c: char| {
                !c.is_ascii_alphanumeric() && c != '_' && c != '-' && c != '='
            });
            let lower = t.to_lowercase();
            let prefixed = [
                "sk-", "ghp_", "gho_", "ghs_", "xoxb-", "xoxp-", "akia", "eyj",
            ]
            .iter()
            .any(|p| lower.starts_with(p) && t.len() >= 12);
            let longmix = t.len() >= 32
                && t.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '_' | '-' | '='))
                && t.chars().any(|c| c.is_ascii_digit())
                && t.chars().any(|c| c.is_ascii_alphabetic());
            if let Some((k, v)) = t.split_once('=')
                && !v.is_empty()
                && KEYS.iter().any(|x| k.to_lowercase().contains(x))
            {
                out.push_str(&w.replace(v, "[redacted]"));
                n += 1;
            } else if prefixed || longmix {
                out.push_str(&w.replace(t, "[redacted]"));
                n += 1;
            } else {
                out.push_str(w);
            }
        }
    }
    (out, n)
}

impl Loaded {
    /// Detects state for `kind` from `text`: kind rules first, then the generic ones; blocked
    /// outranks working outranks idle. Returns the matching rule so it can be explained.
    pub fn detect(&self, kind: &str, text: &str) -> Detection {
        let lines: Vec<&str> = text.lines().collect();
        let sets: Vec<(&'static str, &KindManifest)> = [("kind", kind), ("generic", "generic")]
            .into_iter()
            .filter_map(|(scope, k)| self.manifest.kinds.get(k).map(|m| (scope, m)))
            .collect();
        for want in ["blocked", "working", "idle"] {
            for (scope, km) in &sets {
                for rule in km.rules.iter().filter(|r| r.state == want) {
                    let tail = lines
                        .iter()
                        .rev()
                        .take(rule.tail)
                        .copied()
                        .collect::<Vec<_>>();
                    let low = tail.join("\n").to_lowercase();
                    if rule
                        .contains
                        .iter()
                        .all(|c| low.contains(&c.to_lowercase()))
                    {
                        let ev: Vec<String> = tail
                            .iter()
                            .rev()
                            .filter(|l| {
                                let ll = l.to_lowercase();
                                rule.contains.iter().any(|c| ll.contains(&c.to_lowercase()))
                            })
                            .map(|l| redact(l.trim()).0.chars().take(200).collect())
                            .collect();
                        let fp = sha_hex(&[&rule.id, &ev.join("\n")])[..16].to_string();
                        return Detection {
                            state: match want {
                                "blocked" => "blocked",
                                "working" => "working",
                                _ => "idle",
                            },
                            rule: Some(rule.clone()),
                            scope,
                            evidence: ev,
                            fingerprint: fp,
                        };
                    }
                }
            }
        }
        Detection {
            state: if text.trim().is_empty() {
                "unknown"
            } else {
                "idle"
            },
            rule: None,
            scope: "none",
            evidence: vec![],
            fingerprint: String::new(),
        }
    }

    pub fn kind(&self, kind: &str) -> Option<&KindManifest> {
        self.manifest.kinds.get(kind)
    }
}
