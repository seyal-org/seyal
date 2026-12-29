//! Owner-only run history. Live agent controls keep their existing action scopes.
use super::super::ActionSpec;

pub(super) const SPECS: &[ActionSpec] = &[
    ActionSpec {
        name: "run.list",
        description: "List live and recent runs with status, activity and lineage; cursor/as_of keep filtered pages stable while new runs arrive",
        scope: "read",
        params: "{root_run_id?, disposition?, offset?, limit?, cursor?, as_of?}",
    },
    ActionSpec {
        name: "run.get",
        description: "Inspect one run and its recorded evidence by stable identity",
        scope: "read",
        params: "{run_id}",
    },
    ActionSpec {
        name: "run.reply",
        description: "Read one settled run reply by exact run identity and optional turn generation; retained excerpts may be incomplete",
        scope: "read",
        params: "{run_id, turn?:generation}",
    },
    ActionSpec {
        name: "run.changes",
        description: "Compare the recorded initial and latest Git trees of one linked checkout, including after close",
        scope: "read",
        params: "{run_id, worktree?:integer}",
    },
    ActionSpec {
        name: "run.scan",
        description: "Refresh opt-in Git evidence; optionally accept one owner-authorized candidate path",
        scope: "control",
        params: "{run_id, candidate?:absolute_path}",
    },
    ActionSpec {
        name: "run.timeline",
        description: "Read a byte-bounded page of source-labelled events with first-retained sequence and explicit gap metadata",
        scope: "read",
        params: "{run_id, after?, limit?}",
    },
    ActionSpec {
        name: "run.export",
        description: "Export stored run evidence as JSON or Markdown; large results continue with a snapshot-bound cursor and reject stale snapshots",
        scope: "read",
        params: "{run_id, tree?, format?:json|markdown, limit?, cursor?}",
    },
    ActionSpec {
        name: "run.resume",
        description: "Resume a stopped structured conversation after verifying the saved binding and negotiated session capability",
        scope: "control",
        params: "{run_id, agent?}",
    },
    ActionSpec {
        name: "run.takeover",
        description: "Continue a stopped structured run in its validated PTY profile after confirming the provider process has ended",
        scope: "control",
        params: "{run_id, agent?}",
    },
    ActionSpec {
        name: "run.pin",
        description: "Keep a run and its private refs through retention pruning",
        scope: "control",
        params: "{run_id, pinned:bool}",
    },
    ActionSpec {
        name: "run.prune",
        description: "Preview retention cleanup or apply that exact plan. Never remove worktrees or branches",
        scope: "control",
        params: "{all?:bool, run_id?, digest?}",
    },
];
