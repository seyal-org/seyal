use super::*;

fn pane_environment(row: &Value) -> Option<crate::app::environment_tag::EnvTag> {
    let own = crate::app::environment_tag::parse(&row["environment"]);
    let typed = crate::app::environment_tag::parse(&row["identity"]["typed"]["environment"]);
    let shown = match (own, typed) {
        (Some(own), Some(typed)) if typed.protected && !own.protected => Some(typed),
        (own, typed) => own.or(typed),
    };
    // A Kubernetes pane whose place is not known counts as protected until it is.
    shown.or_else(|| {
        (row["protected_until_known"] == true).then(crate::app::environment_tag::unknown_place)
    })
}

pub(in crate::app) fn pane_rows(state: &Value) -> Vec<PaneRow> {
    // The runtime accepts pane titles up to 256 bytes. Keep the supported title for hover
    // details and accessibility, and let narrow rows shorten it when drawn.
    const TITLE_CHARS: usize = 256;
    state["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let pane = opt(&row["pane"], 64)?;
            let real = opt(&row["title"], TITLE_CHARS).filter(|title| title != &pane);
            let titled = real.is_some() && row["title_source"].as_str() != Some("none");
            let title = real.unwrap_or_else(|| "Terminal".into());
            let agent_title = row["agent_title"]
                .as_str()
                .map(|title| plain(title, TITLE_CHARS));
            // The general row fallback is its title. For a cleaned agent title, that would
            // put the terminal's spinner or repeated location back during disambiguation.
            let folder = opt(&row["folder"], 120).unwrap_or_else(|| {
                if agent_title.is_some() {
                    String::new()
                } else {
                    title.clone()
                }
            });
            let wait = Wait::parse(&row["agent"]["wait"])
                .or_else(|| Wait::parse(&row["agent"]["current_task"]["needs_attention"]));
            let agent = row["agent"].is_object().then(|| AgentChip {
                has_projection: row["agent"].get("state_id").is_some(),
                projection: StateMark::parse(&row["agent"]),
                name: opt(&row["agent"]["agent"], 48).unwrap_or_else(|| "agent".into()),
                kind: opt(&row["agent"]["kind"], 48),
                state: opt(&row["agent"]["state"], 24).unwrap_or_else(|| "unknown".into()),
                source: opt(&row["agent"]["source"], 24).unwrap_or_else(|| "unknown".into()),
                message: opt(&row["agent"]["message"], 160),
                run_id: opt(&row["agent"]["run_id"], 96),
                parent_run_id: opt(&row["agent"]["parent_run_id"], 96),
                root_run_id: opt(&row["agent"]["root_run_id"], 96),
                driver: opt(&row["agent"]["driver"], 64),
                task_id: opt(&row["agent"]["current_task"]["id"], 96),
                task_status: opt(&row["agent"]["current_task"]["state_word"], 32)
                    .or_else(|| opt(&row["agent"]["current_task"]["status"], 32)),
                task_parent: opt(&row["agent"]["current_task"]["parent"], 96),
                task_thread: opt(&row["agent"]["current_task"]["thread"], 96),
            });
            let id = &row["identity"];
            let identity = Identity {
                connection: match id["connection"].as_str() {
                    Some("local") => Connection::Local,
                    Some("remote") => Connection::Remote,
                    _ => Connection::Unknown,
                },
                basis: opt(&id["connection_basis"], 32),
                cwd_verified: id["cwd_source"].as_str().map(|s| s == "process"),
                stale: id["stale"] == true,
                typed: opt(&id["typed"]["saved_label"], 64)
                    .or_else(|| opt(&id["typed"]["destination"], 64)),
            };
            let a = &row["attention"];
            let attention = Attention {
                class: opt(&a["class"], 24).unwrap_or_default(),
                inferred: a["inferred"] == true,
                code: a["code"].as_i64(),
                key: opt(&a["key"], 256),
                hidden: a["hidden"]
                    .is_object()
                    .then(|| a["hidden"]["until_ms"].as_u64()),
            };
            Some(PaneRow {
                identity,
                attention,
                tab: opt(&row["tab"], 64).unwrap_or_default(),
                workspace: opt(&row["workspace"], 64).unwrap_or_default(),
                cwd: opt(&row["cwd"], 4096),
                repo: opt(&row["repo"], 4096),
                project: opt(&row["project"], 4096),
                branch: opt(&row["branch"], 80),
                focused: row["focused"] == true,
                pane,
                title,
                titled,
                agent_title,
                agent_title_task: row["agent_title_task"] == true,
                folder,
                agent,
                process: opt(&row["process"], 128),
                argv: Argv(
                    row["process_argv"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|word| opt(word, ARGV_WORD_CHARS))
                        .take(ARGV_WORDS)
                        .collect(),
                ),
                tile: None,
                status: {
                    // The count of tasks comes from the agent's wait, not the status word.
                    let count = wait
                        .as_ref()
                        .filter(|w| w.kind == WaitKind::Background)
                        .and_then(|w| w.background)
                        .filter(|n| *n >= 1);
                    match row["process_status"].as_str().and_then(Status::parse) {
                        Some(Status::Background(_)) => Some(Status::Background(count)),
                        // Core keeps `idle` for background work and says why only in the wait.
                        Some(Status::Idle)
                            if wait
                                .as_ref()
                                .is_some_and(|w| w.kind == WaitKind::Background) =>
                        {
                            Some(Status::Background(count))
                        }
                        Some(Status::Idle)
                            if wait
                                .as_ref()
                                .is_some_and(|w| w.kind != WaitKind::Background) =>
                        {
                            wait.as_ref().map(Wait::status)
                        }
                        None => wait.as_ref().map(Wait::status),
                        other => other,
                    }
                },
                status_source: opt(&row["process_status_source"], 32),
                wait,
                host: opt(&row["host"], 255),
                endpoint_unknown: row["endpoint"] == "unknown",
                environment: pane_environment(row),
                saved_host: row["saved_host"].as_object().and_then(|_| {
                    Some(crate::app::connections::SavedLocation {
                        id: opt(&row["saved_host"]["id"], 32)?,
                        label: opt(&row["saved_host"]["label"], 64)?,
                    })
                }),
                kube: crate::app::connections_kube::row_kube(row),
                typed_ssh: TypedSsh::parse(&row["identity"]["typed"]),
                exited: row["exited"] == true,
                ended: Ended::parse(&row["ended"]),
                kube_tool: row["kube_tool"] == true,
            })
        })
        .collect()
}
