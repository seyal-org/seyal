//! Typed workflow requests and the file-library contract.
use super::{
    execute,
    fill::Answer,
    import::{self, HistoryShell, ImportFormat, ImportResult},
    library::{self, Library},
    model::{Error, Place, PromptKind, Workflow, parse},
    records::Runs,
    target::{Confirmations, Target},
    trust::Trust,
};
use crate::{
    access::{self, Caller},
    proto::ErrorBody,
    runtime::{ActionSpec, CallResult, Runtime, err, params},
    sync::LockExt,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

macro_rules! action {
    ($name:literal, $scope:literal, $params:literal, $help:literal) => {
        ActionSpec {
            name: concat!("workflow.", $name),
            description: $help,
            scope: $scope,
            params: $params,
        }
    };
}

pub(crate) const SPECS: &[ActionSpec] = &[
    action!(
        "list",
        "read",
        "{project?:string,query?:string,offset?:int,limit?:int}",
        "Find saved workflows by name or command"
    ),
    action!(
        "get",
        "read",
        "{id,project?:string}",
        "Read a workflow definition and its current revision"
    ),
    action!(
        "check",
        "read",
        "{id?,project?:string,source?:string,session?,cwd?:string,shell?:string,answers?:object}",
        "Validate a definition or preview a saved workflow and its target"
    ),
    action!(
        "save",
        "control",
        "{id,project?:string,source:string,revision?:string}",
        "Save a validated workflow definition as a personal edit"
    ),
    action!(
        "delete",
        "control",
        "{id,project?:string,revision?:string}",
        "Delete a saved workflow with Undo"
    ),
    action!(
        "import",
        "read",
        "{files?:[object],history_shell?:string,history?:[string]}",
        "Parse selected files and history entries into unsaved workflow definitions"
    ),
    action!(
        "run",
        "control",
        "{id,project?:string,session?,cwd?:string,shell?:string,answers?:object,secrets?:object,revision?:string,review_revision?:string,confirm_target?:string,type_only?:bool,own_pane?:bool}",
        "Run a saved workflow or insert one command at a shell prompt"
    ),
    action!(
        "stop",
        "control",
        "{run_id:string}",
        "Stop the running step and leave later steps unstarted"
    ),
    action!(
        "resume",
        "control",
        "{run_id:string,answers?:object,secrets?:object,confirm_target?:string}",
        "Retry a failed workflow step"
    ),
    action!(
        "runs",
        "read",
        "{}",
        "Read workflow run records without output or answers"
    ),
];

pub(crate) fn handles(method: &str) -> bool {
    SPECS.iter().any(|spec| spec.name == method)
}

#[derive(Default)]
pub(crate) struct Workflows {
    pub(super) definitions: Mutex<Definitions>,
    pub(super) runs: Mutex<Runs>,
    pub(super) children: Mutex<BTreeSet<i32>>,
    /// Run ID to the session of the pane a run is using now.
    pub(super) panes: Mutex<BTreeMap<String, String>>,
    /// Test hook: the results folder of each pane run.
    /// Test hook: the next pass of a pane run's follow loop fails.
    #[cfg(test)]
    pub(super) test_follow_error: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    pub(super) test_results: Mutex<BTreeMap<String, std::path::PathBuf>>,
    #[cfg(test)]
    pub(super) test_exec_gate: Mutex<Option<std::os::unix::net::UnixStream>>,
    pub(super) confirmations: Mutex<Confirmations>,
}

impl Workflows {
    pub(crate) fn process_roots(&self) -> Vec<i32> {
        self.children.locked().iter().copied().collect()
    }
    /// The sessions of runs that are executing in a pane now.
    pub(crate) fn pane_sessions(&self) -> Vec<String> {
        self.panes.locked().values().cloned().collect()
    }
}

#[derive(Default)]
pub(super) struct Definitions {
    memory: BTreeMap<String, Workflow>,
    trusted: Trust,
    trust_loaded: bool,
    last_answers: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Selector {
    id: String,
    pub(super) project: Option<PathBuf>,
}

#[derive(Clone)]
pub(super) struct Stored {
    pub(super) workflow: Workflow,
    pub(super) identity: String,
    pub(super) project: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Search {
    project: Option<PathBuf>,
    query: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct Check {
    id: Option<String>,
    project: Option<PathBuf>,
    source: Option<String>,
    answers: Option<BTreeMap<String, String>>,
    #[serde(flatten)]
    target: Target,
}

#[derive(Deserialize)]
struct Save {
    #[serde(flatten)]
    selector: Selector,
    source: String,
    revision: Option<String>,
}

#[derive(Deserialize)]
struct Delete {
    #[serde(flatten)]
    selector: Selector,
    revision: Option<String>,
}

#[derive(Deserialize)]
struct Batch {
    #[serde(default)]
    files: Vec<ImportFile>,
    history_shell: Option<HistoryShell>,
    #[serde(default)]
    history: Vec<String>,
}

#[derive(Deserialize)]
struct ImportFile {
    format: ImportFormat,
    source: String,
}

pub(super) fn failure(error: Error) -> ErrorBody {
    match &error {
        Error::Io(e) if e.kind() == std::io::ErrorKind::NotFound => {
            err("not_found", error.to_string())
        }
        Error::Io(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            err("conflict", "a workflow already has that ID")
        }
        Error::Io(_) => err("io", error.to_string()),
        _ => err("invalid_params", error.to_string()),
    }
}

pub(crate) const INVALID_PROMPT_INPUT: &str = "invalid workflow request or prompt values";

fn prompt_params<T: for<'de> Deserialize<'de>>(args: Value) -> Result<T, ErrorBody> {
    serde_json::from_value(args).map_err(|_| err("invalid_params", INVALID_PROMPT_INPUT))
}

pub(super) fn person(rt: &Runtime, caller: &Caller) -> bool {
    !rt.automated_edit_call() && access::acts_for_person(caller)
}

enum Write<'a> {
    Create(&'a Workflow),
    Update(&'a Workflow),
    Restore(&'a Workflow),
    Delete,
}

impl Selector {
    fn library(
        &self,
        rt: &Runtime,
        project: Option<&Path>,
        create: bool,
    ) -> Result<Option<Library>, ErrorBody> {
        library::id(&self.id)?;
        match project {
            Some(project) => Library::project(project, create).map_err(failure),
            None => match &rt.st.dir {
                Some(dir) => Library::mac(dir, create).map_err(failure),
                None => Ok(None),
            },
        }
    }

    pub(super) fn project_path(&self, rt: &Runtime) -> Result<Option<PathBuf>, ErrorBody> {
        self.project
            .as_deref()
            .map(|path| library::project(rt, path))
            .transpose()
    }

    fn read(&self, rt: &Runtime, defs: &Definitions) -> Result<Option<Stored>, ErrorBody> {
        let project = self.project_path(rt)?;
        if let Some(library) = self.library(rt, project.as_deref(), false)? {
            return read_library(&library, &self.id, project);
        }
        Ok(if self.project.is_none() && rt.st.dir.is_none() {
            defs.memory.get(&self.id).cloned().map(|workflow| Stored {
                workflow,
                identity: self.id.clone(),
                project: None,
            })
        } else {
            None
        })
    }

    fn replace(
        &self,
        rt: &Runtime,
        defs: &mut Definitions,
        write: Write<'_>,
    ) -> Result<Option<String>, ErrorBody> {
        let check_capacity = matches!(write, Write::Create(_));
        let (source, create_only) = match write {
            Write::Create(source) | Write::Restore(source) => (Some(source), true),
            Write::Update(source) => (Some(source), false),
            Write::Delete => (None, false),
        };
        if self.project.is_none() && rt.st.dir.is_none() {
            if let Some(source) = source {
                if check_capacity && defs.memory.len() >= library::MAX_ITEMS {
                    return Err(err("busy", "the in-memory workflow library is full"));
                }
                defs.memory.insert(self.id.clone(), source.clone());
            } else {
                defs.memory.remove(&self.id);
            }
            return Ok(None);
        }
        crate::runs_io::exclusive(|| {
            if rt.st.dir.is_some() && !rt.owns_state_dir() {
                return Err(err("busy", "this Core does not own its state directory"));
            }
            let project = self.project_path(rt)?;
            let library = self
                .library(rt, project.as_deref(), source.is_some())?
                .ok_or_else(missing)?;
            if check_capacity && library.ids().map_err(failure)?.full() {
                return Err(err(
                    "busy",
                    "the workflow library is full or could not be fully scanned",
                ));
            }
            library
                .replace(&self.id, source.map(Workflow::source), create_only)
                .map(|warning| {
                    warning.map(|error| {
                        format!("could not sync the workflow directory after deletion: {error}")
                    })
                })
                .map_err(failure)
        })
    }

    fn place(&self) -> Place {
        if self.project.is_some() {
            Place::Project
        } else {
            Place::Mac
        }
    }
}

fn missing() -> ErrorBody {
    err("not_found", "no workflow has that ID in this library")
}

fn read_library(
    library: &Library,
    id: &str,
    project: Option<PathBuf>,
) -> Result<Option<Stored>, ErrorBody> {
    Ok(library.read(id).map_err(failure)?.map(|workflow| Stored {
        workflow,
        identity: format!("{}:{}", library.identity, id),
        project,
    }))
}

impl Stored {
    pub(super) fn revision(&self) -> String {
        Trust::identity(&self.workflow, &self.identity)
    }

    pub(super) fn has_current_project_root(&self) -> bool {
        use std::os::unix::fs::MetadataExt;
        self.project.as_ref().is_none_or(|root| {
            crate::roots::open_absolute_dir(root)
                .and_then(|dir| std::fs::File::from(dir).metadata())
                .is_ok_and(|metadata| {
                    self.identity
                        .starts_with(&format!("{}:{}:", metadata.dev(), metadata.ino()))
                })
        })
    }

    pub(super) fn needs_review(&self, defs: &Definitions) -> bool {
        use super::trust::TrustDecision;
        defs.trusted.decision(&self.workflow, &self.identity, false) == TrustDecision::ShowCommands
    }
}

impl Definitions {
    pub(super) fn get(&self, rt: &Runtime, selector: &Selector) -> Result<Stored, ErrorBody> {
        selector.read(rt, self)?.ok_or_else(missing)
    }

    pub(super) fn load_trust(&mut self, rt: &Runtime) -> Result<(), ErrorBody> {
        if !self.trust_loaded {
            if let Some(dir) = &rt.st.dir {
                match crate::private::read_owned_regular(
                    &dir.join("workflow-trust.json"),
                    64 * 1024 + 1,
                ) {
                    Ok(bytes) if bytes.len() <= 64 * 1024 => {
                        self.trusted = serde_json::from_slice(&bytes)
                            .map_err(|_| err("io", "workflow trust records are invalid"))?;
                    }
                    Ok(_) => {
                        return Err(err("io", "workflow trust records exceed their size limit"));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(err("io", error.to_string())),
                }
            }
            self.trust_loaded = true;
        }
        Ok(())
    }

    pub(super) fn accept(&mut self, rt: &Runtime, stored: &Stored) -> Result<(), ErrorBody> {
        if !stored.needs_review(self) {
            return Ok(());
        }
        let mut next = self.trusted.clone();
        next.accept(&stored.workflow, &stored.identity);
        if let Some(dir) = &rt.st.dir {
            crate::runs_io::exclusive(|| {
                if !rt.owns_state_dir() {
                    return Err(err("busy", "this Core does not own its state directory"));
                }
                let bytes = serde_json::to_vec(&next)
                    .map_err(|_| err("io", "could not encode workflow trust records"))?;
                crate::private::write_durable(&dir.join("workflow-trust.json"), &bytes)
                    .map_err(|error| err("io", error.to_string()))
            })?;
        }
        self.trusted = next;
        Ok(())
    }

    fn defaults(&self, stored: &Stored) -> BTreeMap<String, String> {
        self.last_answers
            .get(&stored.revision())
            .cloned()
            .unwrap_or_default()
    }

    pub(super) fn remember(&mut self, stored: &Stored, answers: &BTreeMap<String, Answer>) {
        while self.last_answers.len() >= library::MAX_ITEMS {
            self.last_answers.pop_first();
        }
        self.last_answers.insert(
            stored.revision(),
            answers
                .iter()
                .filter_map(|(name, answer)| match answer {
                    Answer::Plain(value) => Some((name.clone(), value.clone())),
                    Answer::Secret(_) => None,
                })
                .collect(),
        );
    }
}

fn kind(kind: PromptKind) -> &'static str {
    match kind {
        PromptKind::Text => "text",
        PromptKind::List => "list",
        PromptKind::YesNo => "yes_no",
        PromptKind::File => "file",
        PromptKind::Folder => "folder",
        PromptKind::Server => "server",
        PromptKind::Cluster => "cluster",
        PromptKind::Pod => "pod",
        PromptKind::Secret => "secret",
    }
}

pub(super) fn view(workflow: &Workflow, source: bool) -> Value {
    let prompts: Vec<_> = workflow
        .prompts()
        .iter()
        .map(|p| {
            json!({
                "name":p.name, "kind":kind(p.kind), "choices":p.choices,
            })
        })
        .collect();
    let steps: Vec<_> = workflow
        .steps()
        .iter()
        .map(|s| json!({"line":s.line,"command":s.command}))
        .collect();
    let warnings: Vec<_> = workflow
        .warnings()
        .iter()
        .map(|w| json!({"line":w.line,"message":w.message}))
        .collect();
    let mut out = json!({
        "name":workflow.name(),"place":if workflow.place() == Place::Project {"project"} else {"mac"},
        "pinned":workflow.pinned(),"key":workflow.key(),"prompts":prompts,"steps":steps,"warnings":warnings,
    });
    if source {
        out["source"] = json!(workflow.source());
    }
    out
}

fn saved_view(selector: &Selector, stored: &Stored, defs: &Definitions, source: bool) -> Value {
    let mut out = view(&stored.workflow, source);
    out["id"] = json!(selector.id);
    out["project"] = json!(selector.project);
    out["revision"] = json!(stored.revision());
    out["needs_review"] = json!(stored.needs_review(defs));
    if source {
        out["last_answers"] = json!(if access::acts_for_person(&access::current()) {
            defs.defaults(stored)
        } else {
            BTreeMap::new()
        });
    }
    out
}

fn search(rt: &Runtime, args: Search) -> CallResult {
    let mut defs = rt.workflows.definitions.locked();
    defs.load_trust(rt)?;
    let mut items = Vec::new();
    let mut errors = Vec::new();
    let mut library_errors = Vec::new();
    let query = args.query.unwrap_or_default().to_lowercase();
    let mut push = |id: String,
                    project: Option<&Path>,
                    stored: Result<Option<Stored>, ErrorBody>| {
        match stored {
            Ok(Some(stored))
                if stored.workflow.name().to_lowercase().contains(&query)
                    || stored
                        .workflow
                        .steps()
                        .iter()
                        .any(|s| s.command.to_lowercase().contains(&query)) =>
            {
                let selector = Selector {
                    id,
                    project: project.map(Path::to_path_buf),
                };
                items.push(json!({
                    "id": selector.id, "project": selector.project,
                    "name": stored.workflow.name(), "pinned": stored.workflow.pinned(),
                    "key": stored.workflow.key(), "step_count": stored.workflow.steps().len(),
                    "prompt_count": stored.workflow.prompts().len(),
                    "prompts": stored.workflow.prompts().iter()
                        .map(|p| json!({"name": p.name, "kind": kind(p.kind)})).collect::<Vec<_>>(),
                    "place": if stored.workflow.place() == Place::Project {"project"} else {"mac"},
                    "revision": stored.revision(), "needs_review": stored.needs_review(&defs),
                }));
            }
            Err(error) => errors.push(json!({"id":id,"project":project,"message":error.message})),
            _ => {}
        }
    };
    if let Some(dir) = &rt.st.dir {
        if let Some(library) = Library::mac(dir, false).map_err(failure)? {
            let listing = library.ids().map_err(failure)?;
            for id in listing.ids {
                push(id.clone(), None, read_library(&library, &id, None));
            }
            if let Some(message) = listing.warning {
                library_errors.push(json!({"id":null,"project":null,"message":message}));
            }
        }
    } else {
        for (id, workflow) in &defs.memory {
            push(
                id.clone(),
                None,
                Ok(Some(Stored {
                    workflow: workflow.clone(),
                    identity: id.clone(),
                    project: None,
                })),
            );
        }
    }
    if let Some(project) = args.project {
        let project = library::project(rt, &project)?;
        if let Some(library) = Library::project(&project, false).map_err(failure)? {
            let listing = library.ids().map_err(failure)?;
            for id in listing.ids {
                push(
                    id.clone(),
                    Some(&project),
                    read_library(&library, &id, Some(project.clone())),
                );
            }
            if let Some(message) = listing.warning {
                library_errors.push(json!({"id":null,"project":project,"message":message}));
            }
        }
    }
    errors.extend(library_errors);
    items.sort_by_key(|item| {
        (
            item["pinned"] != true,
            item["place"] != "project",
            item["name"].as_str().unwrap_or_default().to_lowercase(),
        )
    });
    let offset = args.offset.unwrap_or_default();
    let limit = args.limit.unwrap_or(50).clamp(1, library::MAX_ITEMS);
    let total = items.len();
    let items: Vec<_> = items.into_iter().skip(offset).take(limit).collect();
    Ok(json!({"items":items,"errors":errors,"more":offset.saturating_add(limit) < total}))
}

fn check(rt: &Runtime, args: Check) -> CallResult {
    let mut defs = rt.workflows.definitions.locked();
    defs.load_trust(rt)?;
    let (stored, mut result) = match (args.id, args.source) {
        (None, Some(source)) => {
            let workflow = parse(&source).map_err(failure)?;
            let result = view(&workflow, true);
            (
                Stored {
                    workflow,
                    identity: String::new(),
                    project: None,
                },
                result,
            )
        }
        (Some(id), None) => {
            let selector = Selector {
                id,
                project: args.project,
            };
            let stored = defs.get(rt, &selector)?;
            let result = saved_view(&selector, &stored, &defs, true);
            (stored, result)
        }
        _ => {
            return Err(err(
                "invalid_params",
                "provide either a saved workflow ID or the definition to check",
            ));
        }
    };
    drop(defs);
    let protection = args
        .target
        .protection(rt, &stored.workflow, args.answers.as_ref())?;
    let shell = args.target.shell(rt);
    result["preview"] = match shell {
        Ok(shell) => execute::preview(&stored.workflow, args.answers.clone(), shell)?,
        Err(error) => json!({"unavailable":error.message}),
    };
    result["review"] = json!(if result["needs_review"] == true {
        "show_commands"
    } else if !protection.is_empty() {
        "ask_production"
    } else {
        "ready"
    });
    result["protected_targets"] = json!(protection);
    Ok(result)
}

fn save(rt: &Runtime, args: Save) -> CallResult {
    let caller = access::current();
    let approved =
        args.selector.project.is_none() && APPROVED_SAVE.with(|flag| flag.replace(false));
    if !person(rt, &caller) && !approved {
        return Err(err(
            "approval_required",
            "ask the person to approve this definition before saving",
        ));
    }
    let mut defs = rt.workflows.definitions.locked();
    let workflow = parse(&args.source)
        .map_err(failure)?
        .loaded_at(args.selector.place());
    let before = args.selector.read(rt, &defs)?;
    match (&before, &args.revision) {
        (Some(stored), Some(revision)) if *revision == stored.revision() => {}
        (None, None) => {}
        _ => {
            return Err(err(
                "conflict",
                "reload the current definition before replacing it",
            ));
        }
    }
    let write = if before.is_none() {
        Write::Create(&workflow)
    } else {
        Write::Update(&workflow)
    };
    args.selector.replace(rt, &mut defs, write)?;
    let stored = defs.get(rt, &args.selector)?;
    Ok(json!({"id":args.selector.id,"name":stored.workflow.name(),
        "revision":stored.revision(),"project":stored.project,"needs_review":stored.needs_review(&defs)}))
}

#[derive(Clone)]
pub(crate) struct Deleted {
    selector: Selector,
    stored_source: String,
    revision: String,
}

impl Deleted {
    pub(crate) fn apply(&self, rt: &Runtime, undo: bool) -> Result<Option<String>, ErrorBody> {
        let mut defs = rt.workflows.definitions.locked();
        let current = self.selector.read(rt, &defs)?;
        match (undo, current) {
            (true, None) => {
                let workflow = parse(&self.stored_source)
                    .map_err(failure)?
                    .loaded_at(self.selector.place());
                self.selector
                    .replace(rt, &mut defs, Write::Restore(&workflow))
            }
            (false, Some(current)) if current.revision() == self.revision => {
                self.selector.replace(rt, &mut defs, Write::Delete)
            }
            _ => Err(err("conflict", "the workflow changed after this edit")),
        }
    }
}

fn delete(rt: &Runtime, args: Delete) -> CallResult {
    if !person(rt, &access::current()) {
        return Err(err("denied", "workflow deletion requires a person"));
    }
    // Keep deleting and publishing the inverse ordered with save, Undo and Redo.
    let (deleted, change, durability_warning) = {
        let mut defs = rt.workflows.definitions.locked();
        let stored = defs.get(rt, &args.selector)?;
        let revision = stored.revision();
        if args.revision.is_some_and(|expected| expected != revision) {
            return Err(err(
                "conflict",
                "reload the current definition before deleting it",
            ));
        }
        let mut selector = args.selector;
        selector.project = stored.project.clone();
        let durability_warning = selector.replace(rt, &mut defs, Write::Delete)?;
        (
            selector.id.clone(),
            Deleted {
                selector,
                stored_source: stored.workflow.source().into(),
                revision,
            },
            durability_warning,
        )
    };
    let revision = rt.record_workflow_delete(change);
    let mut reply = json!({"deleted":deleted,"undo_revision":revision});
    if let Some(warning) = durability_warning {
        reply["durability_warning"] = json!(warning);
    }
    Ok(reply)
}

fn imported(result: ImportResult) -> Value {
    let items: Vec<_> = result
        .workflows
        .iter()
        .map(|workflow| view(workflow, true))
        .collect();
    let errors: Vec<_> = result
        .errors
        .iter()
        .map(|(index, error)| json!({"index":index,"message":error.to_string()}))
        .collect();
    json!({"items":items,"errors":errors})
}

fn batch(args: Batch) -> CallResult {
    let size = args.files.iter().map(|f| f.source.len()).sum::<usize>()
        + args.history.iter().map(String::len).sum::<usize>();
    if size > 4 * super::model::MAX_BYTES || args.files.len() > 32 || args.history.len() > 128 {
        return Err(err("invalid_params", "choose a smaller import batch"));
    }
    if !args.history.is_empty() && args.history_shell.is_none() {
        return Err(err(
            "invalid_params",
            "choose the shell for the selected history lines",
        ));
    }
    let files = imported(import::import_files(
        args.files
            .iter()
            .map(|file| (file.format, file.source.as_str())),
    ));
    let history = args.history_shell.map(|shell| {
        imported(import::import_history(
            shell,
            args.history.iter().map(String::as_str),
        ))
    });
    Ok(json!({"files":files,"history":history}))
}

thread_local! {
    static APPROVED_SAVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Runtime {
    pub(crate) fn with_workflow_save_approval<T>(&self, call: impl FnOnce() -> T) -> T {
        struct Clear(bool);
        impl Drop for Clear {
            fn drop(&mut self) {
                APPROVED_SAVE.with(|flag| flag.set(self.0));
            }
        }
        let _clear = Clear(APPROVED_SAVE.with(|flag| flag.replace(true)));
        call()
    }

    pub(crate) fn saved_workflow_call(self: &Arc<Self>, method: &str, args: Value) -> CallResult {
        if !args["host_id"].is_null() || !args["forward_id"].is_null() {
            return Err(err(
                "unavailable",
                "call the Core that owns the target workflow",
            ));
        }
        let response = match method {
            "workflow.list" => search(self, params(args)?),
            "workflow.get" => {
                let selector = params(args)?;
                let mut defs = self.workflows.definitions.locked();
                defs.load_trust(self)?;
                let stored = defs.get(self, &selector)?;
                Ok(saved_view(&selector, &stored, &defs, true))
            }
            "workflow.check" => check(self, prompt_params(args)?),
            "workflow.save" => save(self, params(args)?),
            "workflow.delete" => delete(self, params(args)?),
            "workflow.import" => batch(params(args)?),
            "workflow.run" => execute::start(self, prompt_params(args)?),
            "workflow.stop" => execute::stop(self, params(args)?),
            "workflow.resume" => execute::resume(self, prompt_params(args)?),
            "workflow.runs" => execute::list(self),
            _ => Err(err("unknown_method", "unknown workflow action")),
        }?;
        let limit = seyal_protocol::limits::reply_class(method)
            .limit()
            .saturating_sub(1024);
        if serde_json::to_vec(&response).is_ok_and(|encoded| encoded.len() > limit) {
            return Err(err(
                "too_large",
                "workflow reply exceeds the inline limit; narrow the search or import batch",
            ));
        }
        Ok(response)
    }
}
