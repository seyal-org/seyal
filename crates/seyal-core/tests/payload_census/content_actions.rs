/// Every action that takes or returns content (text, data, output, tails, lines, bodies), with how
/// it stays inside a frame. A new action whose parameters look like content must be added here, so
/// someone decides: fits a control frame by construction, or is clamped, paged, chunked or typed
/// `too_large`. (Plugin and extension actions registered at run time are not in the registry and
/// are not covered: they are bounded only by the reply class of their name, `control`, and a typed
/// `too_large` when they pass it.)
pub(super) const CONTENT_ACTIONS: &[(&str, &str)] = &[
    ("agent.reply", "bounded task or run reply text"),
    (
        "run.reply",
        "bounded live reply or one retained reply excerpt",
    ),
    (
        "agent.handover.preview",
        "scrubbed qualified reply is clipped to 4096 UTF-8 bytes; destination and hand-off fields are bounded by the control frame",
    ),
    // The request carries the content: bounded by the 64 KiB control frame (and, for the input
    // methods, by the 16 KiB message limit with `bulk.transfer` above it).
    ("session.send_text", "input message 16 KiB"),
    ("session.type_text", "input message 16 KiB"),
    (
        "session.paste",
        "input message 16 KiB; larger by bulk (1 MiB)",
    ),
    ("pane.new", "text over a message is typed in pieces"),
    (
        "kube.contexts",
        "names only: at most 300 contexts with names of at most 253 bytes and 30 recent ones with their namespaces, in a metadata frame",
    ),
    (
        "kube.open_pane",
        "a context name of at most 253 bytes and a namespace of at most 63: control frame",
    ),
    (
        "kube.pane_set",
        "a pane id, a context name of at most 253 bytes and a namespace of at most 63: control frame",
    ),
    (
        "kube.label_context",
        "a context name of at most 253 bytes and a label name of at most 32: control frame",
    ),
    (
        "kube.namespaces",
        "names only: at most 300 namespace names of at most 63 bytes, in a control frame",
    ),
    (
        "kube.pods",
        "names only: at most 300 pods with names of at most 253 bytes and 8 container names of at most 63, in a metadata frame",
    ),
    (
        "kube.exec_pane",
        "a context, namespace, pod and container name, and at most 16 command arguments of at most 1 KiB: control frame",
    ),
    (
        "kube.logs_pane",
        "a context, namespace and pod name, or a selector of at most 512 bytes: control frame",
    ),
    (
        "kube.port_forward",
        "a context, namespace and target name and at most 8 ports: control frame",
    ),
    ("pane.broadcast_text", "control frame"),
    ("agent.prompt", "32 KiB (MAX_PROMPT_BYTES)"),
    ("agent.queue_reply", "control frame"),
    ("agent.queue_edit", "control frame"),
    (
        "agent.queue_messages",
        "metadata frame: at most 32 entries, each text at most 4096 bytes",
    ),
    (
        "activity.remote_export",
        "48 KiB page of JSON Lines measured as escaped in the reply (EXPORT_PAGE, const-checked under the control frame); `next` pages the rest",
    ),
    (
        "session.search",
        "control frame, up to 100 matches, 96-character objective excerpts and optional 160-character previews",
    ),
    ("agent.mail_send", "control frame"),
    ("agent.report", "control frame"),
    ("agent.start", "control frame"),
    ("agent.start_preset", "control frame"),
    ("agent.delegate", "control frame"),
    ("agent.handover", "control frame"),
    ("agent.task", "control frame; task text 8 KiB"),
    (
        "agent.await",
        "at most 16 tasks, each result bounded to 16 KiB (2 KiB for a handover or delegation; measured at that worst case in tests/agent_orchestration.rs)",
    ),
    (
        "agent.guide",
        "fixed guide text under 8 KiB plus a path and one command, or at most 64 worker capability entries",
    ),
    ("request.create", "control frame"),
    ("task.draft_save", "control frame"),
    ("task.create", "control frame"),
    ("task.update", "control frame"),
    ("remote.write_file", "control frame"),
    ("review.comment", "control frame"),
    ("review.edit", "control frame"),
    ("review.send", "control frame"),
    ("ship.commit", "control frame"),
    ("ship.pr", "control frame"),
    ("ship.merge", "control frame"),
    ("keys.bind", "control frame"),
    ("keys.unbind", "control frame"),
    ("keys.reset", "control frame"),
    ("keys.explain", "control frame"),
    ("theme.import", "control frame"),
    (
        "clipboard.write",
        "control frame (clipboard store is 1 MiB, per item)",
    ),
    ("clipboard.request", "control frame"),
    ("config.validate", "control frame"),
    ("config.check", "control frame"),
    ("tape.parse", "control frame"),
    ("tape.run", "control frame"),
    ("buffer.set", "control frame"),
    ("thread.append", "control frame"),
    ("view.from_output", "control frame"),
    ("tool.register", "control frame"),
    ("publish.commit", "control frame"),
    ("secret.set", "control frame"),
    ("pane.report", "control frame"),
    ("capture.start", "writes to a file, not a frame"),
    ("host.copy_to", "moves files on disk, not through a frame"),
    ("host.copy_from", "moves files on disk, not through a frame"),
    ("host.discover", "control frame"),
    (
        "host.list",
        "metadata listing: at most MAX_PROFILES bounded profiles; `text` is a filter",
    ),
    (
        "worktree.repositories",
        "metadata: at most 64 repositories, each with at most 64 worktrees (paths and branch names)",
    ),
    (
        "connections.environments",
        "metadata: at most 16 labels, each with at most 32 groups (48 chars) and 32 contexts (253 bytes)",
    ),
    ("pane.multi_copy", "control frame"),
    (
        "attachment.put",
        "data fits a frame; larger by bulk kind attachment (8 MiB)",
    ),
    ("bulk.transfer", "chunks of 32 KiB"),
    // The reply carries content: screen class (4 MiB), and clamped or paged to fit.
    (
        "session.copy_command",
        "reply: redacted UTF-8 paged at 512 KiB (PAGE_BYTES), with room for JSON escaping and fixed-size metadata",
    ),
    ("pane.capture", "reply: HARD_MAX 2 MiB"),
    ("job.output", "reply: tail clamped to 512 KiB"),
    ("job.match", "reply: tail clamped to 512 KiB"),
    ("background.detail", "reply: tail at most 64 KiB"),
    ("agent.read", "reply: at most 256 KiB (MAX_READ_BYTES)"),
    (
        "thread.transcript",
        "reply: at most 20 messages, 8 KiB each and 64 KiB in all",
    ),
    (
        "browser.snapshot",
        "reply: at most 10 000 short lines (MAX_SNAPSHOT_LINES), screen class",
    ),
    (
        "browser.events",
        "reply: at most 500 items, each text and url clipped to 2000 characters",
    ),
    ("browser.eval", "reply: value clipped to 64 KiB (MAX_EVAL)"),
    ("browser.fill", "control frame"),
    ("browser.wait", "control frame"),
    ("browser.pick", "control frame"),
    ("files.preview", "reply: at most 128 KiB"),
    ("attachment.get", "reply: downloads paged at 1 MiB"),
    (
        "remote.read_file",
        "reply: files over 1 MiB refused with too_large",
    ),
    (
        "screen.sync",
        "reply: budget clamped to 3 MiB, frames per session",
    ),
    ("session.scroll", "control frame"),
    ("session.wheel", "control frame"),
    ("session.select_drag", "control frame"),
    ("session.send_key", "control frame"),
    ("work.search", "reply: limit"),
    ("actions.search", "reply: limit"),
    ("keys.list", "reply: metadata class"),
    ("keys.export", "reply: metadata class"),
    (
        "keys.import",
        "text or file at most 256 KiB, otherwise none of it is read; the reply lists at most 512 keys and every line left out",
    ),
    ("history.policy", "control frame"),
    ("fan.start", "control frame"),
    (
        "usage.record",
        "control frame; every text field at most 128 characters",
    ),
    (
        "connections.show",
        "a search text of at most 256 characters, a group of at most 48 and a saved host's id: control frame",
    ),
    (
        "host.read_address",
        "a typed line of at most 4096 bytes; the reply holds fields cut from it (at most 16 other options of 64 characters): control frame",
    ),
    (
        "host.typed_list",
        "metadata listing: at most 50 remembered hosts of bounded fields (names of at most 255 bytes, jump 512, two paths of 1024): control frame",
    ),
    (
        "remote.open_typed",
        "a typed line of at most 4096 bytes: control frame",
    ),
    (
        "sshkey.public_key",
        "one public key line of at most 8 KiB, its fingerprint and its path: control frame",
    ),
    (
        "host.known_hosts_path",
        "one path of at most 1024 bytes: control frame",
    ),
    (
        "layout.move",
        "control frame; one location and undo receipt, at most 256 previous rectangles, and a 48 KiB result limit checked before publishing",
    ),
    (
        "token.issue",
        "control frame (the word is `kube_contexts`, a list of context names)",
    ),
    (
        "workflow.check",
        "control request; definition at most 128 KiB (MAX_BYTES), rendered commands at most 96 KiB, encoded reply capped by the metadata frame",
    ),
    (
        "workflow.save",
        "control request and reply; definition at most 128 KiB (MAX_BYTES), including when called without a wire frame",
    ),
];
