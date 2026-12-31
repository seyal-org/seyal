//! Reject hook reports from a shared server that may have inherited a different pane's token.

use crate::{
    agents::{
        identify::{Identified, Via},
        manifest::{Manifest, NativeHookRelaunch, SharedServer},
    },
    platform::process,
};

use crate::{runtime::Runtime, sync::LockExt};
use serde_json::{Value, json};

/// Only fixed ancestry reasons are counted. No commands, paths, or payloads are retained.
#[derive(Default)]
pub(crate) struct IgnoredHookReports(std::collections::BTreeMap<&'static str, u64>);

impl IgnoredHookReports {
    pub(crate) fn diagnostics(&self) -> Option<Value> {
        (!self.0.is_empty()).then(|| json!({"ignored_reports": self.0}))
    }
}

impl Runtime {
    pub(crate) fn note_ignored_hook(&self, pane: &str, session: &str, reason: &'static str) {
        let agents = self.agents.locked();
        if let Some(agent) = agents
            .values()
            .find(|agent| agent.session == session && agent.pane.as_deref() == Some(pane))
        {
            self.x_per(&agent.name, session, |per| {
                let count = per
                    .slots
                    .get_mut::<IgnoredHookReports>()
                    .0
                    .entry(reason)
                    .or_default();
                *count = count.saturating_add(1);
            });
        }
    }
}

pub(crate) fn suppress(kind: &str, installed: Option<&str>) -> bool {
    let installed = match installed
        .map(serde_json::from_str::<SharedServer>)
        .transpose()
    {
        Ok(value) => value,
        Err(_) => return true,
    };
    let builtin = Manifest::builtin();
    let stock = builtin
        .kinds
        .get(kind)
        .and_then(|kind| kind.hooks.as_ref())
        .and_then(|hooks| hooks.shared_server.as_ref());
    if installed.is_none() && stock.is_none() {
        return false;
    }
    let guards = installed.iter().chain(stock);
    let start = std::process::id();
    let shell = i32::try_from(start)
        .ok()
        .and_then(process::session_of)
        .and_then(|pid| u32::try_from(pid).ok());
    inspect(start, |pid| shell == Some(pid), &guards.collect::<Vec<_>>()).unwrap_or(true)
}

fn inspect(
    start: u32,
    at_boundary: impl Fn(u32) -> bool,
    guards: &[&SharedServer],
) -> Option<bool> {
    inspect_with(
        start,
        at_boundary,
        foreign_owner,
        |pid| {
            let identity = process::start_identity(pid)?;
            let parent = process::parent(pid)?;
            let executable = process::executable_name(pid)?;
            Some((parent, identity, shared_server(pid, &executable, guards)?))
        },
        unchanged,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HookRejection {
    NestedAgent,
    SharedServer,
    Unattributable,
}

impl HookRejection {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::NestedAgent => "nested_agent",
            Self::SharedServer => "shared_server",
            Self::Unattributable => "unattributable_process",
        }
    }
}

/// A pane token can be inherited by tool processes. Reject a report from an inner agent
/// before any hook receipt or state can be applied to the outer pane.
pub(crate) fn pane_hook_rejection(
    manifest: &Manifest,
    kind: &str,
    peer: crate::runtime::state::SocketPeer,
    shell: u32,
) -> Option<HookRejection> {
    if process::start_identity(peer.pid) != Some(peer.start) {
        return Some(HookRejection::Unattributable);
    }
    let service = std::process::id();
    let guards = manifest
        .kinds
        .get(kind)
        .and_then(|kind| kind.hooks.as_ref())
        .and_then(|hooks| hooks.shared_server.as_ref());
    let mut chain = AgentChain::default();
    let mut child_script = None;
    let mut child_pid = None;
    let mut rejection = HookRejection::Unattributable;
    let inspected = inspect_with(
        peer.pid,
        |pid| pid == shell || pid == service,
        foreign_owner,
        |pid| {
            if pid == service {
                return None;
            }
            let identity = process::start_identity(pid)?;
            let parent = process::parent(pid)?;
            let executable = process::executable_name(pid)?;
            let guard = guards.as_slice();
            let shared = shared_server(pid, &executable, guard)?;
            let argv = std::cell::OnceCell::new();
            let found = crate::agents::identify::kind_of(
                manifest,
                &executable,
                || argv.get_or_init(|| process::argv(pid)).clone(),
                None,
            );
            let script = found
                .as_ref()
                .filter(|found| found.via == Via::Script)
                .and_then(|found| {
                    let args = argv.get()?.as_ref()?;
                    let marker = manifest.kinds[&found.kind].hook_relaunch_env.as_deref()?;
                    ScriptInvocation::read(pid, args, marker)
                });
            let child = std::mem::replace(&mut child_script, script);
            let script = child_script.as_ref();
            let relaunched = script.zip(child.as_ref()).is_some_and(|(parent, child)| {
                !parent.relaunched
                    && child.relaunched
                    && parent.path == child.path
                    && parent.arguments == child.arguments
            });
            let previous_pid = child_pid.replace(pid);
            let nested = chain.observe(manifest, found, relaunched, |profile| {
                previous_pid.is_some_and(|child_pid| {
                    private_native_child(
                        profile,
                        process::argv(pid).as_deref(),
                        process::argv(child_pid).as_deref(),
                        || {
                            process::executable_path(pid)
                                .zip(process::executable_path(child_pid))
                                .is_some_and(|(parent, child)| parent == child)
                        },
                    )
                })
            });
            if shared {
                rejection = HookRejection::SharedServer;
            } else if nested {
                rejection = HookRejection::NestedAgent;
            }
            Some((parent, identity, shared || nested))
        },
        unchanged,
    );
    (inspected != Some(false)).then_some(rejection)
}

fn private_native_child(
    profile: &NativeHookRelaunch,
    parent: Option<&[String]>,
    child: Option<&[String]>,
    same_image: impl FnOnce() -> bool,
) -> bool {
    !profile.child_args.is_empty()
        && parent.and_then(|args| args.get(1..)).is_some_and(|args| {
            args.iter()
                .take_while(|arg| *arg != "--")
                .any(|arg| arg == &profile.parent_arg)
        })
        && child
            .and_then(|args| args.get(1..))
            .is_some_and(|args| args.starts_with(&profile.child_args))
        && same_image()
}

struct ScriptInvocation {
    path: std::path::PathBuf,
    arguments: Vec<String>,
    relaunched: bool,
}

impl ScriptInvocation {
    fn read(pid: u32, argv: &[String], marker: &str) -> Option<Self> {
        let relaunched = match process::environment(pid, &[marker])?.as_slice() {
            [] => false,
            [(_, value)] if value == "true" => true,
            _ => return None,
        };
        let at = argv
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, arg)| !arg.starts_with('-'))?
            .0;
        let script = std::path::Path::new(&argv[at]);
        let path = if script.is_absolute() {
            script.canonicalize().ok()?
        } else {
            std::path::PathBuf::from(process::cwd(pid)?)
                .join(script)
                .canonicalize()
                .ok()?
        };
        // Arguments are compared only for opted-in script relaunches and never reported.
        Some(Self {
            path,
            arguments: argv[at + 1..].to_vec(),
            relaunched,
        })
    }
}

#[derive(Default)]
struct AgentChain {
    seen: Option<String>,
    child: Option<Identified>,
}

impl AgentChain {
    /// An interpreter can wrap its immediate same-kind native child. A shell or another
    /// program between them ends the exception.
    fn observe(
        &mut self,
        manifest: &Manifest,
        found: Option<Identified>,
        relaunched: bool,
        native_relaunch: impl FnOnce(&NativeHookRelaunch) -> bool,
    ) -> bool {
        let previous = std::mem::replace(&mut self.child, found);
        let Some(found) = self.child.as_ref() else {
            return false;
        };
        // Package managers may use an intermediate shell to run their package entrypoint.
        if found.via == Via::Package && self.seen.as_deref() == Some(found.kind.as_str()) {
            return false;
        }
        if relaunched
            && found.via == Via::Script
            && previous
                .as_ref()
                .is_some_and(|child| child.via == Via::Script && child.kind == found.kind)
            && manifest
                .kinds
                .get(&found.kind)
                .is_some_and(|kind| kind.hook_relaunch_env.is_some())
        {
            return false;
        }
        if previous
            .as_ref()
            .is_some_and(|child| child.via == Via::Name && child.kind == found.kind)
            && (found.via == Via::Script
                || (found.via == Via::Name
                    && manifest.kinds[&found.kind]
                        .hook_native_relaunch
                        .as_ref()
                        .is_some_and(native_relaunch)))
        {
            return false;
        }
        self.seen.replace(found.kind.clone()).is_some()
    }
}

fn foreign_owner(pid: u32) -> bool {
    process::owner_uid(pid).is_some_and(|uid| uid != crate::platform::sys::euid())
}

fn unchanged(pid: u32, parent: u32, identity: (u64, u64)) -> bool {
    process::start_identity(pid) == Some(identity) && process::parent(pid) == Some(parent)
}

fn shared_server(pid: u32, executable: &str, guards: &[&SharedServer]) -> Option<bool> {
    for guard in guards.iter().filter(|guard| guard.executable == executable) {
        let args = process::argv(pid)?;
        if guard
            .argv
            .iter()
            .all(|marker| args.iter().skip(1).any(|arg| arg == marker))
        {
            return Some(true);
        }
    }
    Some(false)
}

fn inspect_with(
    start: u32,
    at_boundary: impl Fn(u32) -> bool,
    foreign_owner: impl Fn(u32) -> bool,
    mut read: impl FnMut(u32) -> Option<(u32, (u64, u64), bool)>,
    unchanged: impl Fn(u32, u32, (u64, u64)) -> bool,
) -> Option<bool> {
    let mut pid = start;
    let mut chain = Vec::new();
    let stable = |chain: &[(u32, u32, (u64, u64))]| {
        chain
            .iter()
            .all(|&(pid, parent, identity)| unchanged(pid, parent, identity))
            .then_some(false)
    };
    for _ in 0..32 {
        if pid == 1 {
            return stable(&chain);
        }
        let Some((parent, identity, shared)) = read(pid) else {
            return if at_boundary(pid) || (pid != start && foreign_owner(pid)) {
                stable(&chain)
            } else {
                None
            };
        };
        if shared {
            return Some(true);
        }
        if at_boundary(pid) {
            chain.push((pid, parent, identity));
            return stable(&chain);
        }
        if parent == 0 || parent == pid || chain.iter().any(|&(seen, _, _)| seen == parent) {
            return None;
        }
        chain.push((pid, parent, identity));
        pid = parent;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct RecordedChain {
        kind: String,
        launch: String,
        evidence: String,
        expected: String,
        nodes: Vec<RecordedProcess>,
    }

    #[derive(Clone, serde::Deserialize)]
    struct RecordedProcess {
        exe: String,
        kind: Option<String>,
        via: Option<String>,
        script_basename: Option<String>,
        relaunch_child: Option<bool>,
        #[serde(default)]
        same_script_and_args_as_child: bool,
        #[serde(default)]
        shared_server: bool,
    }

    fn recorded_chains() -> impl Iterator<Item = RecordedChain> {
        include_str!("../../tests/fixtures/agents/hook-process-chains.jsonl")
            .lines()
            .map(|row| serde_json::from_str(row).expect("recorded hook chain"))
    }

    fn replay(manifest: &Manifest, nodes: &[RecordedProcess]) -> Option<HookRejection> {
        let mut chain = AgentChain::default();
        let mut child = None::<&RecordedProcess>;
        for node in nodes {
            assert!(
                !node.exe.contains('/'),
                "only executable basenames belong in the fixture"
            );
            let found = node.kind.as_ref().map(|kind| {
                let via = match node.via.as_deref() {
                    Some("name") => Via::Name,
                    Some("script") => Via::Script,
                    Some("package") => Via::Package,
                    _ => panic!("recorded classification without evidence"),
                };
                if via == Via::Name {
                    assert_eq!(
                        crate::agents::identify::kind_of(manifest, &node.exe, || None, None),
                        Some(Identified {
                            kind: kind.clone(),
                            via
                        }),
                    );
                }
                Identified {
                    kind: kind.clone(),
                    via,
                }
            });
            if node.shared_server {
                return Some(HookRejection::SharedServer);
            }
            let relaunched = node.same_script_and_args_as_child
                && node.relaunch_child == Some(false)
                && child.is_some_and(|c| c.relaunch_child == Some(true));
            if chain.observe(manifest, found, relaunched, |_| false) {
                return Some(HookRejection::NestedAgent);
            }
            child = Some(node);
        }
        None
    }

    #[test]
    fn recorded_hook_process_chains_replay_own_and_nested_launches() {
        let manifest = Manifest::builtin();
        let cases: Vec<_> = recorded_chains().collect();
        assert!(cases.iter().any(|case| case.expected == "nested_agent"));
        assert!(cases.iter().any(|case| case.expected == "shared_server"));
        let kinds: std::collections::BTreeSet<_> = cases.iter().map(|case| &case.kind).collect();
        assert_eq!(kinds.len(), 9);
        for kind in kinds {
            for launch in ["direct", "shell", "wrapper"] {
                assert!(
                    cases
                        .iter()
                        .any(|case| case.kind == *kind && case.launch == launch),
                    "missing {kind} {launch} chain"
                );
            }
        }
        for case in cases {
            assert!(matches!(case.evidence.as_str(), "hook" | "running_process"));
            let actual = replay(&manifest, &case.nodes).map_or("allow", HookRejection::reason);
            assert_eq!(actual, case.expected, "{} {}", case.kind, case.launch);
        }
    }

    #[test]
    fn an_immediate_same_kind_script_can_wrap_the_native_agent_but_a_shell_breaks_the_pair() {
        let manifest = Manifest::builtin();
        let mut case = recorded_chains()
            .find(|case| {
                case.nodes.iter().any(|node| {
                    node.script_basename.as_deref().is_some_and(|name| {
                        node.kind
                            .as_ref()
                            .and_then(|kind| manifest.kinds.get(kind))
                            .is_some_and(|kind| {
                                kind.hook_launcher_scripts
                                    .iter()
                                    .any(|script| script == name)
                            })
                    })
                })
            })
            .expect("recorded interpreter launcher");
        let at = case
            .nodes
            .iter()
            .position(|node| node.script_basename.is_some())
            .unwrap();
        case.nodes[at].script_basename = Some("wrapper.py".into());
        assert_eq!(replay(&manifest, &case.nodes), None);
        case.nodes.insert(
            at,
            RecordedProcess {
                exe: "sh".into(),
                kind: None,
                via: None,
                script_basename: None,
                relaunch_child: None,
                same_script_and_args_as_child: false,
                shared_server: false,
            },
        );
        assert_eq!(
            replay(&manifest, &case.nodes),
            Some(HookRejection::NestedAgent)
        );
    }

    #[test]
    fn native_ancestry_uses_the_recorded_executable_basenames() {
        let manifest = Manifest::builtin();
        for kind in ["amp", "droid", "opencode"] {
            let case = recorded_chains()
                .find(|case| case.kind == kind && case.launch == "direct")
                .unwrap();
            let native = case.nodes.iter().find(|node| node.exe == kind).unwrap();
            assert_eq!(
                crate::agents::identify::kind_of(&manifest, &native.exe, || None, None),
                Some(Identified {
                    kind: kind.into(),
                    via: Via::Name
                }),
            );
        }
    }

    #[test]
    fn a_private_native_server_needs_the_launcher_flag_child_arguments_and_same_image() {
        let manifest = Manifest::builtin();
        let profile = manifest.kinds["opencode"]
            .hook_native_relaunch
            .as_ref()
            .unwrap();
        let parent = ["opencode", "--standalone"].map(String::from);
        let child = ["opencode", "serve", "--stdio", "--port", "0"].map(String::from);
        assert!(private_native_child(
            profile,
            Some(&parent),
            Some(&child),
            || true
        ));
        assert!(!private_native_child(
            profile,
            Some(&parent),
            Some(&child),
            || false
        ));
        assert!(!private_native_child(
            profile,
            Some(&parent[..1]),
            Some(&child),
            || true
        ));
        assert!(!private_native_child(
            profile,
            Some(&parent),
            Some(&child[..1]),
            || true
        ));

        let native = Identified {
            kind: "opencode".into(),
            via: Via::Name,
        };
        let mut adjacent = AgentChain::default();
        assert!(!adjacent.observe(&manifest, Some(native.clone()), false, |_| false));
        assert!(!adjacent.observe(&manifest, Some(native.clone()), false, |_| true));
        let mut nested = AgentChain::default();
        assert!(!nested.observe(&manifest, Some(native.clone()), false, |_| false));
        assert!(!nested.observe(&manifest, None, false, |_| false));
        assert!(nested.observe(&manifest, Some(native), false, |_| unreachable!()));
    }

    #[test]
    fn a_native_nested_agent_is_detected_on_either_side_of_the_tool_shell() {
        let mut manifest = Manifest::builtin();
        let peer = "peer-fixture";
        manifest.kinds.insert(
            peer.into(),
            crate::agents::manifest::KindManifest {
                process_names: vec![peer.into()],
                ..Default::default()
            },
        );
        for other in ["amp", "droid", "opencode"] {
            for (inner, outer) in [(peer, other), (other, peer)] {
                let mut chain = AgentChain::default();
                let identify =
                    |exe| crate::agents::identify::kind_of(&manifest, exe, || None, None);
                assert!(!chain.observe(&manifest, identify(inner), false, |_| false));
                assert!(!chain.observe(&manifest, identify("sh"), false, |_| false));
                assert!(chain.observe(&manifest, identify(outer), false, |_| unreachable!()));
            }
        }
    }

    #[test]
    fn two_scripts_with_a_different_invocation_are_still_nested() {
        let manifest = Manifest::builtin();
        let mut case = recorded_chains()
            .find(|case| case.nodes.iter().any(|n| n.same_script_and_args_as_child))
            .expect("recorded script relaunch");
        let parent = case
            .nodes
            .iter_mut()
            .find(|n| n.same_script_and_args_as_child)
            .unwrap();
        parent.same_script_and_args_as_child = false;
        assert_eq!(
            replay(&manifest, &case.nodes),
            Some(HookRejection::NestedAgent)
        );
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn the_kernel_reports_the_current_process_owner() {
        assert_eq!(
            process::owner_uid(std::process::id()),
            Some(crate::platform::sys::euid())
        );
    }

    #[test]
    fn pane_shell_or_unreadable_foreign_ancestor_ends_the_hook_walk() {
        let read = |pid| (pid == 3).then_some((2, (7, 9), false));
        assert_eq!(
            inspect_with(3, |pid| pid == 2, |_| false, read, |_, _, _| true),
            Some(false)
        );
        assert_eq!(
            inspect_with(3, |_| false, |pid| pid == 2, read, |_, _, _| true),
            Some(false)
        );
        assert_eq!(
            inspect_with(3, |_| false, |_| false, read, |_, _, _| true),
            None
        );
        assert_eq!(
            inspect_with(3, |_| false, |pid| pid == 2, read, |_, _, _| false),
            None
        );
    }
}
