//! Keymap tools on top of the registry: presets, explanations, a doctor and export (ACT-014,
//! ACT-016, ACT-034). Clients read the same answers, so a terminal and a phone agree.

use crate::sync::LockExt;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::runtime::{ACTIONS, CallResult, Runtime, err, params};
use crate::workspace::keys::{
    Binding, MODES, Source, context_ok, normalize_in, parse_prefixes, view,
};

/// Chords a terminal cannot tell apart from another key without the enhanced keyboard protocol.
const LEGACY: &[(&str, &str)] = &[
    ("ctrl+i", "tab"),
    ("ctrl+m", "enter"),
    ("ctrl+j", "newline"),
    ("ctrl+h", "backspace"),
    ("ctrl+[", "escape"),
];
const NEEDS_PROTOCOL: &[&str] = &["enter", "tab", "backspace", "space"];

const VISIBILITIES: [&str; 3] = ["primary", "advanced", "automation"];

pub(super) type Entry = (&'static str, &'static str, &'static str, &'static str, bool);

/// The prefix preset: sequences that start with the prefix chord (`ctrl+b` is replaced by
/// `keys.prefix`). Sequences are not in the default key table; this installs them on request.
const PRESET_PREFIX: &[Entry] = &[
    ("global", "ctrl+b c", "tab.create", "null", false),
    ("global", "ctrl+b x", "pane.close", "null", false),
    ("global", "ctrl+b z", "pane.zoom", "null", false),
    (
        "global",
        "ctrl+b d",
        "pane.split",
        r#"{"dir":"right"}"#,
        false,
    ),
    (
        "global",
        "ctrl+b s",
        "pane.split",
        r#"{"dir":"down"}"#,
        false,
    ),
    (
        "global",
        "ctrl+b n",
        "tab.navigate",
        r#"{"direction":"next"}"#,
        false,
    ),
    (
        "global",
        "ctrl+b p",
        "tab.navigate",
        r#"{"direction":"previous"}"#,
        false,
    ),
    (
        "global",
        "ctrl+b l",
        "tab.history",
        r#"{"direction":"back"}"#,
        false,
    ),
    (
        "global",
        "ctrl+b o",
        "pane.cycle",
        r#"{"direction":"next","wrap":true}"#,
        false,
    ),
    (
        "global",
        "ctrl+b left",
        "pane.focus_directional",
        r#"{"direction":"left"}"#,
        false,
    ),
    (
        "global",
        "ctrl+b right",
        "pane.focus_directional",
        r#"{"direction":"right"}"#,
        false,
    ),
    (
        "global",
        "ctrl+b up",
        "pane.focus_directional",
        r#"{"direction":"up"}"#,
        false,
    ),
    (
        "global",
        "ctrl+b down",
        "pane.focus_directional",
        r#"{"direction":"down"}"#,
        false,
    ),
    (
        "global",
        "ctrl+b 0",
        "tab.select",
        r#"{"last":true}"#,
        false,
    ),
    ("global", "ctrl+b 1", "tab.select", r#"{"index":0}"#, false),
    ("global", "ctrl+b 2", "tab.select", r#"{"index":1}"#, false),
    ("global", "ctrl+b 3", "tab.select", r#"{"index":2}"#, false),
    ("global", "ctrl+b 4", "tab.select", r#"{"index":3}"#, false),
    ("global", "ctrl+b 5", "tab.select", r#"{"index":4}"#, false),
    ("global", "ctrl+b 6", "tab.select", r#"{"index":5}"#, false),
    ("global", "ctrl+b 7", "tab.select", r#"{"index":6}"#, false),
    ("global", "ctrl+b 8", "tab.select", r#"{"index":7}"#, false),
    ("global", "ctrl+b 9", "tab.select", r#"{"index":8}"#, false),
    ("global", "ctrl+b b", "pane.balance", "null", false),
    ("global", "ctrl+b r", "pane.rotate_split", "null", false),
    ("global", "ctrl+b [", "copymode.enter", "null", false),
    ("global", "ctrl+b ,", "tab.rename", "null", false),
    ("global", "ctrl+b &", "tab.close", "null", false),
    ("global", "ctrl+b w", "session.search", "null", false),
];

/// Mode-style bindings: entering a mode gives the keyboard to its context until escape.
const PRESET_MODAL: &[Entry] = &[
    (
        "global",
        "ctrl+alt+f",
        "keys.mode",
        r#"{"mode":"focus"}"#,
        false,
    ),
    (
        "global",
        "ctrl+alt+t",
        "keys.mode",
        r#"{"mode":"tab"}"#,
        false,
    ),
    (
        "global",
        "ctrl+alt+p",
        "keys.mode",
        r#"{"mode":"pane"}"#,
        false,
    ),
    (
        "focus",
        "h",
        "pane.focus_directional",
        r#"{"direction":"left"}"#,
        true,
    ),
    (
        "focus",
        "j",
        "pane.focus_directional",
        r#"{"direction":"down"}"#,
        true,
    ),
    (
        "focus",
        "k",
        "pane.focus_directional",
        r#"{"direction":"up"}"#,
        true,
    ),
    (
        "focus",
        "l",
        "pane.focus_directional",
        r#"{"direction":"right"}"#,
        true,
    ),
    ("focus", "escape", "keys.mode", r#"{"mode":"none"}"#, false),
    (
        "tab",
        "h",
        "tab.navigate",
        r#"{"direction":"previous"}"#,
        true,
    ),
    ("tab", "l", "tab.navigate", r#"{"direction":"next"}"#, true),
    ("tab", "n", "tab.create", "null", false),
    ("tab", "x", "tab.close", "null", false),
    ("tab", "escape", "keys.mode", r#"{"mode":"none"}"#, false),
    ("pane", "d", "pane.split", r#"{"dir":"right"}"#, false),
    ("pane", "s", "pane.split", r#"{"dir":"down"}"#, false),
    ("pane", "x", "pane.close", "null", false),
    ("pane", "z", "pane.zoom_toggle", "null", false),
    ("pane", "escape", "keys.mode", r#"{"mode":"none"}"#, false),
];

#[derive(Deserialize, Default)]
struct A {
    name: Option<String>,
    #[serde(default)]
    dry_run: bool,
    /// For the prefix style: install the current table even when the style is already in use.
    #[serde(default)]
    refresh: bool,
    chord: Option<String>,
    context: Option<String>,
    mode: Option<String>,
    format: Option<String>,
}

impl Runtime {
    /// The actions added to the key registry; `None` for the ones the registry itself serves.
    pub(crate) fn keymap_call(
        self: &std::sync::Arc<Self>,
        method: &str,
        p: &Value,
    ) -> Option<CallResult> {
        if method == "keys.import" {
            return Some(self.keys_import(p));
        }
        let f: fn(&Runtime, A) -> CallResult = match method {
            "keys.preset" => Runtime::keys_preset,
            "keys.doctor" => |rt, _| rt.keys_doctor(),
            "keys.explain" => Runtime::keys_explain,
            "keys.export" => Runtime::keys_export,
            "keys.mode" => Runtime::keys_mode,
            _ => return None,
        };
        Some(params::<A>(p.clone()).and_then(|a| f(self, a)))
    }

    fn keys_mode(&self, a: A) -> CallResult {
        let mode = a
            .mode
            .ok_or_else(|| err("invalid_params", "missing mode"))?;
        if mode == "none" {
            return Ok(json!({"mode": null, "bindings": []}));
        }
        if !MODES.contains(&mode.as_str()) {
            return Err(err(
                "not_found",
                format!("no mode {mode}; modes are {MODES:?}"),
            ));
        }
        let prefixes = self.key_prefixes();
        let reg = self.st.keys.locked();
        let bindings: Vec<Value> = reg
            .effective(&prefixes)
            .iter()
            .filter(|((c, _), _)| *c == mode)
            .map(view)
            .collect();
        Ok(json!({"mode": mode, "bindings": bindings, "exit": "escape",
            "repeat_ms": self.setting_int("keys.repeat_ms")}))
    }

    fn keys_preset(&self, a: A) -> CallResult {
        let name = a
            .name
            .ok_or_else(|| err("invalid_params", "missing name"))?;
        // A person who already has the prefix style keeps the keys they have, also when they
        // apply it again; `refresh` asks for the current table on purpose. The old table is the
        // one whose `d` or `s` splits the pane (in the current table `d` closes the window and `s` is free).
        let in_use = {
            let reg = self.st.keys.locked();
            reg.presets.iter().any(|(key, preset)| {
                preset == "prefix"
                    && (key.1.ends_with(" d") || key.1.ends_with(" s"))
                    && matches!(reg.user.get(key), Some(Some(b)) if b.action == "pane.split")
            })
        };
        let entries: &[Entry] = match name.as_str() {
            "prefix" if in_use && !a.refresh => PRESET_PREFIX,
            "prefix" => super::keypreset_tmux::PRESET_TMUX,
            "modal" => PRESET_MODAL,
            "standard" | "none" => &[],
            _ => {
                return Err(err(
                    "not_found",
                    "presets are prefix, modal and standard (remove all preset bindings)",
                ));
            }
        };
        let prefixes = self.key_prefixes();
        let mut reg = self.st.keys.locked();
        // A preset replaces the previous preset's bindings, never the user's own.
        let old: Vec<_> = reg.presets.keys().cloned().collect();
        let mut applied = Vec::new();
        let mut skipped = Vec::new();
        let mut unsupported = Vec::new();
        let mut staged: Vec<((String, String), Binding)> = Vec::new();
        for (ctx, raw, action, prm, repeat) in entries {
            // The preset's own prefix is whatever prefix the user chose.
            let raw = match raw.strip_prefix("ctrl+b ") {
                Some(rest) => format!("{} {rest}", prefixes[0]),
                None => (*raw).to_string(),
            };
            let chord = match normalize_in(ctx, &raw) {
                Ok(c) => c,
                Err(e) => {
                    unsupported.push(json!({"context": ctx, "chord": raw, "reason": e}));
                    continue;
                }
            };
            if !ACTIONS.iter().any(|x| x.name == *action) {
                unsupported.push(json!({"context": ctx, "chord": chord, "reason": format!("no action {action}")}));
                continue;
            }
            let key = ((*ctx).to_string(), chord.clone());
            let existing = reg.effective(&prefixes).get(&key).cloned();
            let mine = old.contains(&key);
            if let Some((b, src)) = existing
                && !mine
                && (src != Source::Default || b.action != *action)
            {
                skipped.push(json!({"context": ctx, "chord": chord, "kept": b.action, "source": src.name(), "wanted": action}));
                continue;
            }
            applied.push(json!({"context": ctx, "chord": chord, "action": action}));
            staged.push((
                key,
                Binding {
                    action: (*action).into(),
                    params: serde_json::from_str(prm).unwrap_or(Value::Null),
                    repeat: *repeat,
                },
            ));
        }
        let before = reg.own();
        if !a.dry_run {
            for key in old {
                reg.user.remove(&key);
                reg.presets.remove(&key);
            }
            for (key, b) in staged {
                reg.presets.insert(key.clone(), name.clone());
                reg.user.insert(key, Some(b));
            }
            reg.freeze_if_poisoned(self.st.keys.is_poisoned());
            reg.save();
        }
        let changed = reg.own() != before;
        drop(reg);
        if changed {
            self.emit(
                "keys.changed",
                json!({"action": "keys.preset", "preset": name}),
            );
        }
        Ok(
            json!({"preset": name, "dry_run": a.dry_run, "applied": applied, "skipped_conflicts": skipped, "unsupported": unsupported}),
        )
    }

    fn keys_explain(&self, a: A) -> CallResult {
        let context = a.context.unwrap_or_else(|| "global".into());
        if !context_ok(&context) {
            return Err(err(
                "invalid_params",
                "context must be 1..32 of [a-z0-9_.-]",
            ));
        }
        let raw = a
            .chord
            .ok_or_else(|| err("invalid_params", "missing chord"))?;
        let chord = match normalize_in(&context, &raw) {
            Ok(c) => c,
            Err(e) => return Ok(json!({"valid": false, "chord": raw, "error": e})),
        };
        let prefixes = self.key_prefixes();
        let all = self.st.keys.locked().effective(&prefixes);
        let direct = all.get(&(context.clone(), chord.clone()));
        let lead = format!("{chord} ");
        let next: Vec<Value> = all
            .iter()
            .filter(|((c, k), _)| *c == context && k.starts_with(&lead))
            .map(|((_, k), (b, src))| json!({"chord": k[lead.len()..], "action": b.action, "params": b.params, "source": src.name()}))
            .collect();
        let mut notes = note_for(&chord);
        if prefixes.contains(&chord) {
            notes.push("this is a prefix chord: it starts the sequences listed in next".into());
        }
        Ok(json!({"valid": true, "chord": chord, "context": context,
            "binding": direct.map(|(b, s)| json!({"action": b.action, "params": b.params, "repeat": b.repeat, "source": s.name(),
                "title": ACTIONS.iter().find(|x| x.name == b.action).map(|x| x.description)})),
            "prefix": !next.is_empty(), "next": next, "notes": notes}))
    }

    fn keys_doctor(&self) -> CallResult {
        let setting = self.setting_str("keys.prefix");
        let (prefixes, bad_prefix) = parse_prefixes(&setting);
        let reg = self.st.keys.locked();
        let all = reg.effective(&prefixes);
        let mut findings: Vec<Value> = Vec::new();
        let mut add = |level: &str, kind: &str, ctx: &str, chord: &str, msg: String| {
            findings.push(json!({"level": level, "kind": kind, "context": ctx, "chord": chord, "message": msg}));
        };
        for b in bad_prefix {
            add(
                "warning",
                "unsupported",
                "global",
                "",
                format!("keys.prefix: {b}"),
            );
        }
        for (ctx, chord, why) in &reg.dropped {
            add(
                "warning",
                "unsupported",
                ctx,
                chord,
                format!("a stored binding was ignored: {why}"),
            );
        }
        for ((ctx, chord), (b, _)) in &all {
            if !ACTIONS.iter().any(|a| a.name == b.action) {
                add(
                    "error",
                    "unavailable_action",
                    ctx,
                    chord,
                    format!("{} is not a registered action", b.action),
                );
            }
            if ctx != "global"
                && !MODES.contains(&ctx.as_str())
                && let Some((g, _)) = all.get(&("global".to_string(), chord.clone()))
            {
                add(
                    "info",
                    "shadows_global",
                    ctx,
                    chord,
                    format!("shadows {} in global", g.action),
                );
            }
            for n in note_for(chord) {
                add("warning", "terminal_support", ctx, chord, n);
            }
            // A complete binding that is also the start of a longer sequence can never fire
            // the longer one.
            let lead = format!("{chord} ");
            if all.keys().any(|(c, k)| c == ctx && k.starts_with(&lead)) {
                add(
                    "warning",
                    "prefix_shadow",
                    ctx,
                    chord,
                    format!(
                        "{} is bound, so the sequences that start with it are unreachable",
                        b.action
                    ),
                );
            }
        }
        for prefix in &prefixes {
            if let Some((b, _)) = all.get(&("global".to_string(), prefix.clone())) {
                add(
                    "warning",
                    "prefix_collision",
                    "global",
                    prefix,
                    format!("the prefix is also bound directly to {}", b.action),
                );
            }
        }
        let errors = findings.iter().filter(|f| f["level"] == "error").count();
        Ok(
            json!({"ok": findings.iter().all(|f| f["level"] == "info"), "errors": errors, "prefixes": prefixes, "findings": findings}),
        )
    }

    fn keys_export(&self, a: A) -> CallResult {
        let prefixes = self.key_prefixes();
        let reg = self.st.keys.locked();
        let rows: Vec<Value> = reg.effective(&prefixes).iter().map(view).collect();
        match a.format.as_deref().unwrap_or("json") {
            "json" => Ok(json!({"format": "json", "prefixes": prefixes, "bindings": rows})),
            "text" => {
                let mut out = String::new();
                for r in &rows {
                    out.push_str(&format!(
                        "{}\t{}\t{}\t{}\t{}\n",
                        r["context"].as_str().unwrap_or(""),
                        r["chord"].as_str().unwrap_or(""),
                        r["action"].as_str().unwrap_or(""),
                        r["params"],
                        r["source"].as_str().unwrap_or("")
                    ));
                }
                Ok(json!({"format": "text", "text": out}))
            }
            _ => Err(err("invalid_params", "format is json or text")),
        }
    }
}

/// Why a terminal may not deliver this chord as written.
fn note_for(chord: &str) -> Vec<String> {
    let mut out = Vec::new();
    for step in chord.split(' ') {
        if let Some((_, what)) = LEGACY.iter().find(|(c, _)| *c == step) {
            out.push(format!(
                "{step} is the same byte as {what} in a plain terminal; only the native client tells them apart"
            ));
        }
        let key = step.rsplit('+').next().unwrap_or("");
        let shift = step.split('+').any(|m| m == "shift");
        let ctrl = step.split('+').any(|m| m == "ctrl");
        if (ctrl && shift && key.chars().count() == 1)
            || (shift && NEEDS_PROTOCOL.contains(&key))
            || (ctrl && NEEDS_PROTOCOL.contains(&key))
        {
            out.push(format!(
                "{step} needs the enhanced keyboard protocol; a plain terminal sends the unmodified key"
            ));
        }
    }
    out
}

/// The refusal for want of `scope`: a code, a sentence and the scope to ask for. An action that
/// declares none is refused as such: no grant would help.
fn needs_scope(scope: &str) -> (&'static str, String, Option<String>) {
    if scope.is_empty() {
        return ("not_granted", "declares no scope".into(), None);
    }
    (
        "needs_scope",
        format!("needs scope {scope}"),
        Some(scope.to_owned()),
    )
}

impl Runtime {
    /// Why `caller`'s grant refuses `method`, for a listing: a code, a sentence and the missing
    /// scope. `None` when the grant allows it for some target the caller has. The gate itself
    /// answers, asked about the targets `context` names or else the caller's own, so a listing
    /// cannot say more than a call would be allowed. Where a pane's own agent must name a child, a
    /// workspace or a task and `context` does not, the question is which one, not the grant.
    pub(super) fn grant_refusal(
        &self,
        caller: &crate::access::Caller,
        method: &str,
        context: &serde_json::Map<String, Value>,
    ) -> Option<(&'static str, String, Option<String>)> {
        let named = |key: &str| context.get(key).filter(|v| !v.is_null());
        let scope = self.action_scope(method)?;
        let mut params = serde_json::Map::new();
        if caller.allows_action(method) && crate::access::spawn_source(caller).is_some() {
            // A pane token must say what to run; until the context does, that is what is missing.
            let ctx = Value::Object(context.clone());
            if crate::orch_view::explicit_intent(method, &ctx).is_some() {
                return Some((
                    "needs_context",
                    "needs argv: say what to run".to_owned(),
                    Some("argv".to_owned()),
                ));
            }
            for k in ["argv", "text"] {
                if let Some(v) = named(k) {
                    params.insert(k.to_owned(), v.clone());
                }
            }
            let by_agent = crate::agents::spawn::decided_by_spawn(method);
            let key = match method {
                "tab.create" => Some("workspace"),
                "pane.close" => Some("pane"),
                "session.close" => Some("session"),
                _ => crate::agents::spawn::target_param(method),
            };
            match key.and_then(|k| Some((k, named(k)?))) {
                Some((k, v)) => {
                    params.insert(k.to_owned(), v.clone());
                }
                None if by_agent
                    && matches!(scope.as_str(), "read" | "input")
                    && !caller.has(&scope) => {}
                None if by_agent || key.is_some() => return None,
                None => {}
            }
        }
        for (key, kind) in crate::access::target_params(method) {
            let own = match kind {
                "session" => &caller.sessions,
                "pane" => &caller.panes,
                "kube_context" => &caller.kube_contexts,
                _ => &caller.hosts,
            };
            let own = || {
                own.as_ref()
                    .and_then(|l| l.first())
                    .map(|v| v.as_str().into())
            };
            if let Some(v) = named(key).cloned().or_else(own) {
                params.insert(key.to_owned(), v);
            }
        }
        let e = self.gate(caller, method, &Value::Object(params)).err()?;
        // Refused whatever it names: no target would help.
        let by_kind = !caller.allows_action(method)
            || self.policy_of(method).is_none()
            || crate::access::person_only(caller, method);
        Some(
            if let Some(scope) = e.message.strip_prefix(&format!("{method} needs scope ")) {
                needs_scope(scope)
            } else if by_kind {
                ("not_granted", e.message, None)
            } else {
                ("outside_targets", e.message, None)
            },
        )
    }

    /// Why `spec` cannot run for `caller` here, for a listing: the grant, the scopes asked for, a
    /// target the context lacks (`subject` is the one a row supplies itself) and the state of the
    /// runtime. `None` when it can run.
    pub(super) fn listing_unavailable(
        &self,
        caller: &crate::access::Caller,
        spec: &crate::runtime::ActionSpec,
        context: &serde_json::Map<String, Value>,
        scopes: Option<&[String]>,
        subject: Option<&str>,
    ) -> Option<(&'static str, String, Option<String>)> {
        let mut why = self.grant_refusal(caller, spec.name, context).or_else(|| {
            let held = scopes?
                .iter()
                .any(|s| *s == spec.scope || (spec.scope == "task" && s == "control"));
            (!held).then(|| needs_scope(spec.scope))
        });
        if why.is_none() {
            for arg in crate::schema::parse(spec.params) {
                if arg.required
                    && matches!(
                        arg.name.as_str(),
                        "pane" | "tab" | "session" | "workspace" | "host_id"
                    )
                    && subject != Some(arg.name.as_str())
                    && context.get(&arg.name).is_none_or(Value::is_null)
                {
                    let reason = match arg.name.as_str() {
                        "host_id" => "choose a host".to_owned(),
                        name => format!("needs a {name}"),
                    };
                    why = Some(("needs_context", reason, Some(arg.name.clone())));
                    break;
                }
            }
        }
        if why.is_none()
            && let Some(crate::packs::Owner::Pack(id)) = crate::packs::owner_of(spec.name)
            && self.pack_state(id) == crate::packs::PackState::Off
        {
            let title = crate::packs::pack(id).map_or(id, |p| p.title);
            why = Some(if self.pack_lock_refusal(id).is_some() {
                (
                    "locked",
                    format!("the {title} pack is locked off by device policy"),
                    Some(id.to_owned()),
                )
            } else {
                (
                    "pack_off",
                    format!(
                        "the {title} pack is off; a person can turn it on (setting packs.{id})"
                    ),
                    Some(id.to_owned()),
                )
            });
        }
        if why.is_none()
            && let Some((code, reason)) = self.state_unavailable(spec.name, context)
        {
            why = Some((code, reason.to_owned(), None));
        }
        why
    }

    /// Palette search (ACT-002): ranked actions with shortcut and availability.
    pub(crate) fn actions_search(&self, p: Value) -> CallResult {
        #[derive(Deserialize)]
        struct S {
            query: Option<String>,
            scopes: Option<Vec<String>>,
            #[serde(default)]
            context: serde_json::Map<String, Value>,
            #[serde(default)]
            available: bool,
            /// Only these visibilities (primary, advanced, automation). Absent: every action.
            visibility: Option<Vec<String>>,
            /// Only actions the shipped catalogue has an entry for (plugin actions have none).
            #[serde(default)]
            catalogued: bool,
            limit: Option<usize>,
            /// Rows skipped before the page; `matches` is the whole count.
            #[serde(default)]
            offset: usize,
            /// Rows without `args`, `params` and the long technical text; `actions.describe`
            /// gives those for the one row a person chooses.
            #[serde(default)]
            brief: bool,
            /// The row menu of a row of this kind (layout, agent, tab, pane, workspace): the
            /// actions the catalogue lists for it, in menu order, instead of a ranked search.
            row: Option<String>,
        }
        let a: S = params(p)?;
        if let Some(kind) = a.row.as_deref() {
            return self.row_menu(kind, &a.context, a.scopes.as_deref(), a.available);
        }
        let query = a.query.unwrap_or_default();
        if let Some(only) = &a.visibility
            && let Some(bad) = only
                .iter()
                .find(|v| !crate::presentation::VISIBILITIES.contains(&v.as_str()))
        {
            return Err(err(
                "invalid_params",
                format!(
                    "visibility {bad:?} is not one of {:?}",
                    crate::presentation::VISIBILITIES
                ),
            ));
        }
        let prefixes = self.key_prefixes();
        let keys = self.st.keys.locked().effective(&prefixes);
        let user = crate::presentation::user_overrides();
        // Availability is for whoever asks: what their grant refuses is not offered as runnable.
        let caller = crate::access::current();
        // The `scopes` filter, the same for built-in and plugin rows.
        let filtered = |scope: &str| {
            let scopes = a.scopes.as_ref()?;
            let held = scopes
                .iter()
                .any(|s| s == scope || (scope == "task" && s == "control"));
            (!held).then(|| needs_scope(scope))
        };
        let chords = |name: &str| -> Vec<(String, Value, String)> {
            let mut v: Vec<_> = keys
                .iter()
                .filter(|((c, _), (b, _))| c == "global" && b.action == name)
                .map(|((_, k), (b, src))| (k.clone(), b.params.clone(), src.name()))
                .collect();
            v.sort_by_key(|(k, _, _)| (k.split(' ').count(), k.len(), k.clone()));
            v
        };
        // Keep title matches in front before cutting a catalogue page. The existing scores
        // still decide order among title matches and among the other matches.
        let title_query = crate::schema::normalize_query(if a.catalogued { &query } else { "" });
        let words: Vec<_> = title_query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect();
        let has_title_words = |title: &str| {
            let title = crate::schema::normalize_query(title);
            let parts = title.split(|c: char| !c.is_alphanumeric());
            words
                .iter()
                .all(|word| parts.clone().any(|part| part.starts_with(word)))
        };
        let mut rows = Vec::new();
        for plugin in self.plugin_action_specs() {
            if a.catalogued {
                continue;
            }
            let name = plugin["name"].as_str().unwrap_or("").to_owned();
            let desc = plugin["description"].as_str().unwrap_or("").to_owned();
            let shown = crate::presentation::for_plugin(&name, &desc);
            if let Some(only) = &a.visibility
                && !only.contains(&shown.visibility)
            {
                continue;
            }
            let plain = |text: &str| crate::schema::rank(text, &query).filter(|r| *r < 1000);
            let Some(best) = [
                crate::schema::rank_words(&shown.title, &query),
                crate::schema::rank(&shown.title, &query),
                plain(&name).map(|r| r + 1),
                plain(&desc).map(|r| r + 20),
            ]
            .into_iter()
            .flatten()
            .min() else {
                continue;
            };
            let mut row = plugin.clone();
            if a.brief {
                // The long technical text is for the one row a person chooses.
                row = json!({"name": name, "id": name, "scope": plugin["scope"], "plugin": plugin["plugin"]});
            }
            row["presentation"] = shown.to_json_for(Some(&desc));
            row["shortcuts"] = json!([]);
            let why = self
                .grant_refusal(&caller, &name, &a.context)
                .or_else(|| filtered(plugin["scope"].as_str().unwrap_or("")));
            if a.available && why.is_some() {
                continue;
            }
            row["available"] = json!(why.is_none());
            if let Some((code, reason, detail)) = why {
                row["unavailable_reason"] = json!(reason);
                row["unavailable_code"] = json!(code);
                row["unavailable_detail"] = json!(detail);
            }
            rows.push(((false, best, 900_000), row));
        }
        for spec in ACTIONS.iter() {
            let shown = crate::presentation::resolve(spec, &user);
            if a.catalogued && !shown.listed {
                continue;
            }
            if let Some(only) = &a.visibility
                && !only.contains(&shown.visibility)
            {
                continue;
            }
            // The customer title ranks first; the id and keywords only as a plain match, so a
            // scattered-letter hit never comes from text the person was not shown.
            let plain = |text: &str| crate::schema::rank(text, &query).filter(|r| *r < 1000);
            let best = [
                crate::schema::rank_words(&shown.title, &query),
                crate::schema::rank(&shown.title, &query),
                plain(spec.name).map(|r| r + 1),
                crate::schema::rank_words(spec.name, &query).map(|r| r + 1),
                // Aliases the catalogue or the user chose rank as a near-title match; the words
                // of the id only as a plain match.
                shown
                    .keywords
                    .iter()
                    .filter_map(|w| plain(w))
                    .min()
                    .map(|r| r + 1),
                crate::schema::name_keywords(spec)
                    .iter()
                    .filter_map(|w| plain(w))
                    .min()
                    .map(|r| r + 5),
                plain(&shown.description).map(|r| r + 20),
            ]
            .into_iter()
            .flatten()
            .min();
            let Some(best) = best else { continue };
            let why =
                self.listing_unavailable(&caller, spec, &a.context, a.scopes.as_deref(), None);
            if a.available && why.is_some() {
                continue;
            }
            let all = chords(spec.name);
            let mut row = if a.brief {
                json!({"name": spec.name, "id": spec.name, "scope": spec.scope,
                    "presentation": shown.to_json_for(Some(spec.description))})
            } else {
                crate::schema::describe_with(spec, "core", &shown)
            };
            row["shortcut"] = json!(
                all.iter()
                    .find(|(_, p, _)| p.is_null())
                    .map(|(k, _, _)| k.clone())
            );
            row["shortcuts"] = json!(
                all.iter()
                    .take(4)
                    .map(|(k, p, src)| json!({"chord": k, "params": p, "source": src}))
                    .collect::<Vec<_>>()
            );
            row["available"] = json!(why.is_none());
            row["unavailable_reason"] = json!(why.as_ref().map(|w| w.1.clone()));
            row["unavailable_code"] = json!(why.as_ref().map(|w| w.0));
            row["unavailable_detail"] = json!(why.as_ref().and_then(|w| w.2.clone()));
            let fallback = !words.is_empty()
                && !has_title_words(&shown.title)
                && !shown.variants.iter().any(|v| has_title_words(&v.title));
            let tier = VISIBILITIES.iter().position(|v| *v == shown.visibility);
            rows.push((
                (
                    fallback,
                    best,
                    tier.unwrap_or(9) * 100_000 + shown.order.min(99_999),
                ),
                row,
            ));
        }
        // A bare "undo" also covers recovering a close. Offer the direct action before
        // the history picker, and both before narrower commands such as Undo Theme Preview.
        let undo = crate::schema::normalize_query(&query) == "undo";
        let order = |name: Option<&str>| match (undo, name) {
            (true, Some("edit.undo")) => 0,
            (true, Some("closed.reopen_last")) => 1,
            (true, Some("closed.list")) => 2,
            _ => 3,
        };
        rows.sort_by(|(x_rank, x), (y_rank, y)| {
            let x_name = x["name"].as_str();
            let y_name = y["name"].as_str();
            (order(x_name), x_rank, x_name).cmp(&(order(y_name), y_rank, y_name))
        });
        let total = rows.len();
        let shown: Vec<Value> = rows
            .into_iter()
            .skip(a.offset)
            .take(a.limit.unwrap_or(30).min(100))
            .map(|(_, row)| row)
            .collect();
        Ok(json!({"results": shown, "matches": total}))
    }
}

#[cfg(test)]
mod tests {
    use super::needs_scope;

    #[test]
    fn an_undeclared_scope_is_said_to_be_undeclared() {
        let (code, reason, ask_for) = needs_scope("");
        assert_eq!(
            (code, reason.as_str()),
            ("not_granted", "declares no scope")
        );
        assert_eq!(ask_for, None);
        let (code, reason, ask_for) = needs_scope("control");
        assert_eq!(
            (code, reason.as_str()),
            ("needs_scope", "needs scope control")
        );
        assert_eq!(ask_for.as_deref(), Some("control"));
    }
}
