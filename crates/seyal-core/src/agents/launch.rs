//! The one place that turns "kind + optional argv / resume id" into the program to spawn.
//!
//! Every path that starts or restarts an agent (direct start, preset, fan-out, restore,
//! inventory) resolves through here, against the active manifest. A kind is data: its launch
//! command and optional resume prefix live in the manifest, never in a code branch. Nothing is
//! guessed: a kind without a resume form cannot be resumed, and an unknown kind needs an explicit
//! argv. The caller checks that the program exists before anything is started.

use super::manifest::Loaded;
use crate::proto::ErrorBody;
use crate::runtime::err;
use std::cell::RefCell;

const MAX_ARGS: usize = 64;
const MAX_ARG_BYTES: usize = 4096;

/// How the argv was chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The caller gave the argv; the kind only labels it.
    Explicit,
    /// The kind's declared launch command.
    Kind,
    /// The kind's declared resume prefix plus the conversation id.
    Resume,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub argv: Vec<String>,
    pub origin: Origin,
}

thread_local! {
    static START_OVERRIDE: RefCell<Option<BoundOverride>> = const { RefCell::new(None) };
}

struct BoundOverride {
    runtime: usize,
    name: Option<String>,
    kind: String,
    explicit_argv: Option<Vec<String>>,
    profile_sha256: Option<String>,
    launch: Resolved,
}

/// Carry an already checked, typed launch through a synchronous composed `agent.start` call.
pub(crate) fn with_resolved<T>(
    runtime: &std::sync::Arc<crate::runtime::Runtime>,
    name: Option<&str>,
    kind: &str,
    explicit_argv: Option<&[String]>,
    profile_sha256: Option<String>,
    launch: Resolved,
    f: impl FnOnce() -> T,
) -> T {
    struct Reset(Option<BoundOverride>);
    impl Drop for Reset {
        fn drop(&mut self) {
            START_OVERRIDE.with(|slot| *slot.borrow_mut() = self.0.take());
        }
    }
    let previous = START_OVERRIDE.with(|slot| {
        slot.replace(Some(BoundOverride {
            runtime: std::sync::Arc::as_ptr(runtime) as usize,
            name: name.map(str::to_owned),
            kind: kind.to_owned(),
            explicit_argv: explicit_argv.map(<[String]>::to_vec),
            profile_sha256,
            launch,
        }))
    });
    let _reset = Reset(previous);
    f()
}

pub(crate) fn take_resolved(
    runtime: &std::sync::Arc<crate::runtime::Runtime>,
    name: &str,
    kind: &str,
    explicit_argv: Option<&[String]>,
    profile_sha256: &str,
) -> Result<Option<Resolved>, ErrorBody> {
    let Some(bound) = START_OVERRIDE.with(|slot| slot.borrow_mut().take()) else {
        return Ok(None);
    };
    if bound.runtime != std::sync::Arc::as_ptr(runtime) as usize
        || bound.name.as_deref() != Some(name)
        || bound.kind != kind
        || bound.explicit_argv.as_deref() != explicit_argv
    {
        return Err(err(
            "stale",
            "the composed launch no longer matches its admitted agent, kind or argv",
        ));
    }
    if bound
        .profile_sha256
        .as_deref()
        .is_some_and(|expected| expected != profile_sha256)
    {
        return Err(err("stale", "the launch profile changed after admission"));
    }
    Ok(Some(bound.launch))
}

pub(crate) fn bind_name(
    runtime: &std::sync::Arc<crate::runtime::Runtime>,
    name: &str,
) -> Result<(), ErrorBody> {
    START_OVERRIDE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(bound) = slot.as_mut() else {
            return Ok(());
        };
        if bound.runtime != std::sync::Arc::as_ptr(runtime) as usize
            || bound
                .name
                .as_deref()
                .is_some_and(|expected| expected != name)
        {
            return Err(err(
                "stale",
                "the composed launch name changed after admission",
            ));
        }
        bound.name = Some(name.to_owned());
        Ok(())
    })
}

/// A conversation id is passed as one argument and must never read as an option.
pub(crate) fn resume_id_ok(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('-')
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Parse the whole explicit command. Dropping a malformed argument would silently execute
/// a different command, and treating malformed input as absent could launch the profile default.
pub(crate) fn explicit_argv(value: &serde_json::Value) -> Result<Option<Vec<String>>, ErrorBody> {
    if value.is_null() {
        return Ok(None);
    }
    let args: Vec<String> = serde_json::from_value(value.clone())
        .map_err(|_| err("invalid_params", "argv must be an array of strings"))?;
    check_argv(&args)?;
    Ok(Some(args))
}

/// Argv bounds shared by every launch path.
pub(crate) fn check_argv(argv: &[String]) -> Result<(), ErrorBody> {
    if argv.is_empty() {
        return Err(err("invalid_params", "argv is empty"));
    }
    if argv.len() > MAX_ARGS
        || argv
            .iter()
            .any(|a| a.len() > MAX_ARG_BYTES || a.contains('\0'))
    {
        return Err(err(
            "invalid_params",
            "argv: at most 64 arguments of 4096 bytes, no NUL",
        ));
    }
    Ok(())
}

impl Loaded {
    /// The kind's declared launch command, if it has one.
    pub fn launch_command(&self, kind: &str) -> Option<&[String]> {
        self.kind(kind)
            .map(|k| k.command.as_slice())
            .filter(|c| !c.is_empty())
    }

    /// The argv that resumes conversation `id` for `kind`, if the kind declares a resume form
    /// and the id is acceptable.
    pub fn resume_argv(&self, kind: &str, id: &str) -> Option<Vec<String>> {
        let prefix = self
            .kind(kind)
            .map(|k| &k.resume)
            .filter(|r| !r.is_empty())?;
        resume_id_ok(id).then(|| prefix.iter().cloned().chain([id.to_string()]).collect())
    }

    /// Chooses the program for a start. A resume request never combines with an explicit argv
    /// (that would silently drop one of them) and never falls back to a fresh start.
    pub fn resolve_launch(
        &self,
        kind: &str,
        argv: Option<&[String]>,
        resume: Option<&str>,
    ) -> Result<Resolved, ErrorBody> {
        let explicit = argv.filter(|v| !v.is_empty());
        let mut resolved = match (resume, explicit) {
            (Some(_), Some(_)) => {
                return Err(err(
                    "invalid_params",
                    "give either argv or resume, not both",
                ));
            }
            (Some(id), None) => Resolved {
                argv: self.resume_argv(kind, id).ok_or_else(|| {
                    err("unsupported", "cannot resume this kind or id; start fresh")
                })?,
                origin: Origin::Resume,
            },
            (None, Some(v)) => Resolved {
                argv: v.to_vec(),
                origin: Origin::Explicit,
            },
            (None, None) => Resolved {
                argv: self
                    .launch_command(kind)
                    .ok_or_else(|| {
                        err("invalid_params", format!("unknown kind {kind}; give argv"))
                    })?
                    .to_vec(),
                origin: Origin::Kind,
            },
        };
        if resolved.origin != Origin::Explicit
            && let Some(program) = resolved.argv.first_mut()
            && program.contains('/')
            && !std::path::Path::new(program).is_absolute()
        {
            let service_path = std::env::current_dir()
                .ok()
                .and_then(|cwd| cwd.join(&*program).canonicalize().ok())
                .filter(|path| path.is_file())
                .ok_or_else(|| {
                    err(
                        "not_installed",
                        "the configured profile program path does not exist from the service directory",
                    )
                })?;
            *program = service_path.to_string_lossy().into_owned();
        }
        check_argv(&resolved.argv)?;
        Ok(resolved)
    }
}

impl crate::runtime::Runtime {
    /// The resume argv for `kind`/`id` from the active manifest, if the kind declares one.
    pub(crate) fn resume_argv_for(&self, kind: &str, id: &str) -> Option<Vec<String>> {
        self.x_inner(|i| i.manifest.active.clone())
            .resume_argv(kind, id)
    }

    /// Resolves a launch against the active manifest (see [`Loaded::resolve_launch`]).
    pub(crate) fn launch_for(
        &self,
        kind: &str,
        argv: Option<&[String]>,
        resume: Option<&str>,
    ) -> Result<Resolved, ErrorBody> {
        let active = self.x_inner(|i| i.manifest.active.clone());
        let mut launch = active.resolve_launch(kind, argv, resume)?;
        if launch.origin != Origin::Explicit {
            launch.argv[0] = self.resolve_program(&launch.argv[0], launch.origin)?;
            self.add_private_server_flag(active.kind(kind), &mut launch);
        }
        Ok(launch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::manifest::Manifest;

    fn loaded() -> Loaded {
        let m = Manifest::builtin();
        Loaded {
            manifest: m,
            source: "test".into(),
            sha256: String::new(),
            loaded_ms: 0,
        }
    }

    fn s(a: &[&str]) -> Vec<String> {
        a.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn built_in_resume_forms_match_the_recorded_ones() {
        let l = loaded();
        assert_eq!(
            l.resume_argv("claude", "abc-123").unwrap(),
            s(&["claude", "--resume", "abc-123"])
        );
        assert_eq!(l.resume_argv("codex", "x").unwrap()[1], "resume");
        assert_eq!(
            l.resume_argv("pi", "x").unwrap(),
            s(&["pi", "--session", "x"])
        );
        assert!(l.resume_argv("claude", "--evil").is_none());
        assert!(l.resume_argv("claude", "a b").is_none() && l.resume_argv("claude", "").is_none());
    }

    #[test]
    fn built_in_launches_use_the_profiled_interactive_command() {
        let l = loaded();
        for k in ["claude", "codex", "gemini", "amp", "pi", "droid", "copilot"] {
            assert_eq!(l.launch_command(k).unwrap(), s(&[k]).as_slice(), "{k}");
        }
        assert_eq!(l.launch_command("opencode").unwrap(), s(&["opencode"]));
        for (kind, flag) in [
            ("codex", "--no-daemon"),
            ("opencode", "--standalone"),
            ("antigravity", "--no-server"),
        ] {
            assert_eq!(
                l.kind(kind).unwrap().private_server_flag.as_deref(),
                Some(flag)
            );
        }
        assert_eq!(
            l.launch_command("bob").unwrap(),
            s(&["bob", "chat"]).as_slice()
        );
        assert_eq!(
            l.resume_argv("bob", "session-id").unwrap(),
            s(&["bob", "chat", "--resume", "session-id"])
        );
        assert!(l.launch_command("generic").is_none());
        assert!(l.launch_command("nope").is_none());
    }

    #[test]
    fn resolution_is_explicit_about_what_it_chose() {
        let l = loaded();
        let r = l.resolve_launch("claude", None, None).unwrap();
        assert_eq!((r.argv, r.origin), (s(&["claude"]), Origin::Kind));
        let own = s(&["./my-agent", "--x"]);
        let r = l.resolve_launch("zeta", Some(&own), None).unwrap();
        assert_eq!((r.argv, r.origin), (own.clone(), Origin::Explicit));
        let r = l.resolve_launch("codex", None, Some("id1")).unwrap();
        assert_eq!(
            (r.argv, r.origin),
            (s(&["codex", "resume", "id1"]), Origin::Resume)
        );
    }

    #[test]
    fn nothing_is_guessed() {
        let l = loaded();
        assert_eq!(
            l.resolve_launch("zeta", None, None).unwrap_err().code,
            "invalid_params"
        );
        assert_eq!(
            l.resolve_launch("zeta", None, Some("x")).unwrap_err().code,
            "unsupported"
        );
        assert_eq!(
            l.resolve_launch("claude", None, Some("--evil"))
                .unwrap_err()
                .code,
            "unsupported"
        );
        let own = s(&["x"]);
        assert_eq!(
            l.resolve_launch("claude", Some(&own), Some("id"))
                .unwrap_err()
                .code,
            "invalid_params"
        );
        let nul = s(&["a\0b"]);
        assert!(l.resolve_launch("zeta", Some(&nul), None).is_err());
        let many: Vec<String> = (0..65).map(|i| i.to_string()).collect();
        assert!(l.resolve_launch("zeta", Some(&many), None).is_err());
    }

    #[test]
    fn composed_launch_override_is_bound_to_identity_and_profile_revision() {
        let rt = std::sync::Arc::new(crate::runtime::Runtime::new());
        let argv = s(&["/bin/sh", "-c", "true"]);
        let mismatch = with_resolved(
            &rt,
            Some("expected"),
            "fixture",
            Some(&argv),
            Some("profile-a".into()),
            Resolved {
                argv: argv.clone(),
                origin: Origin::Kind,
            },
            || take_resolved(&rt, "other", "fixture", Some(&argv), "profile-a"),
        )
        .unwrap_err();
        assert_eq!(mismatch.code, "stale");

        let drift = with_resolved(
            &rt,
            Some("expected"),
            "fixture",
            Some(&argv),
            Some("profile-a".into()),
            Resolved {
                argv: argv.clone(),
                origin: Origin::Kind,
            },
            || take_resolved(&rt, "expected", "fixture", Some(&argv), "profile-b"),
        )
        .unwrap_err();
        assert_eq!(drift.code, "stale");
    }
}
