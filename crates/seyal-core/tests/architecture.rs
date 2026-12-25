//! Static architecture checks (F07): every source file has one owner domain, imports only go
//! down the layer order (upward imports are listed debt that may only shrink), the kernel and the
//! catch-all modules do not reach adapters, adapters stay out of runtime internals, catch-all
//! directories get no new files, and no new catch-all module appears. Reads `src/` and
//! `ownership.txt`; nothing is compiled or run. The prose is `docs/runtime.md`.
//!
//! The checks run on an in-memory tree, so mutation tests below feed them a deliberately broken
//! tree and require a failure for each rule.
//!
//! Limits (also in docs/runtime.md): only `use`/path imports are seen. A call through a method of
//! `impl Runtime` defined in another domain's file is a cross-domain call this scan cannot see.
//! Domain code may import the kernel and the kernel shells (`runtime/state.rs`, ...) freely.
mod common;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

const OWNERSHIP: &str = include_str!("../ownership.txt");

#[derive(Default)]
struct Ownership {
    prefixes: Vec<(String, String)>,
    layers: Vec<String>,
    /// `debt <file> <target>`: one source file's upward import of one target: a top-level module, or
    /// the imported file itself for a directory with several owners (`runtime/`).
    debt: BTreeSet<(String, String)>,
    frozen_dirs: Vec<String>,
    frozen_files: BTreeSet<String>,
    kernel_debt: BTreeSet<(String, String)>,
}

impl Ownership {
    fn parse(text: &str) -> Ownership {
        let mut o = Ownership::default();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let w: Vec<&str> = line.split_whitespace().collect();
            match w.as_slice() {
                ["layers", rest @ ..] => o.layers = rest.iter().map(|s| s.to_string()).collect(),
                ["frozen-dirs", rest @ ..] => {
                    o.frozen_dirs = rest.iter().map(|s| s.to_string()).collect();
                }
                ["frozen-file", f] => {
                    o.frozen_files.insert(f.to_string());
                }
                ["kernel-debt", a, b] => {
                    o.kernel_debt.insert((a.to_string(), b.to_string()));
                }
                ["debt", a, b] => {
                    o.debt.insert((a.to_string(), b.to_string()));
                }
                [path, domain] => o.prefixes.push((path.to_string(), domain.to_string())),
                _ => panic!("ownership.txt: cannot read {line:?}"),
            }
        }
        o
    }

    fn domain_of(&self, file: &str) -> Option<&str> {
        self.prefixes
            .iter()
            .filter(|(p, _)| file == p || file.starts_with(&format!("{p}/")))
            .max_by_key(|(p, _)| p.len())
            .map(|(_, d)| d.as_str())
    }

    fn layer(&self, domain: &str) -> usize {
        self.layers
            .iter()
            .position(|l| l == domain)
            .unwrap_or_else(|| panic!("{domain} is not a layer"))
    }
}

/// Source files by path relative to `src` (without the `bin` programs).
type Tree = BTreeMap<String, String>;

fn disk_tree() -> Tree {
    fn walk(dir: &Path, base: &Path, out: &mut Tree) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, base, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let rel = p
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                if !rel.starts_with("bin/") {
                    out.insert(rel, fs::read_to_string(&p).unwrap());
                }
            }
        }
    }
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut t = Tree::new();
    walk(&base, &base, &mut t);
    t
}

/// The text with comments and the insides of string and char literals replaced by spaces (newlines
/// kept), so braces, `#[cfg(test)]` and paths inside them are never read as code.
fn blank(text: &str) -> String {
    let b = text.as_bytes();
    let (mut out, mut i) = (String::with_capacity(text.len()), 0);
    let blanked = |s: &str| {
        s.chars()
            .map(|c| if c == '\n' { '\n' } else { ' ' })
            .collect::<String>()
    };
    while i < b.len() {
        let rest = &text[i..];
        if rest.starts_with("//") {
            let end = rest.find('\n').unwrap_or(rest.len());
            out.push_str(&blanked(&rest[..end]));
            i += end;
        } else if rest.starts_with("/*") {
            let (mut depth, mut j) = (1, 2);
            while j < rest.len() && depth > 0 {
                if rest[j..].starts_with("/*") {
                    depth += 1;
                    j += 2;
                } else if rest[j..].starts_with("*/") {
                    depth -= 1;
                    j += 2;
                } else {
                    j += rest[j..].chars().next().map_or(1, char::len_utf8);
                }
            }
            out.push_str(&blanked(&rest[..j]));
            i += j;
        } else if rest.starts_with('r')
            && !glued(b, i)
            && rest[1..].trim_start_matches('#').starts_with('"')
        {
            let hashes = rest[1..].len() - rest[1..].trim_start_matches('#').len();
            let close = format!("\"{}", "#".repeat(hashes));
            let end = rest[2 + hashes..]
                .find(&close)
                .map_or(rest.len(), |e| 2 + hashes + e + close.len());
            out.push_str(&blanked(&rest[..end]));
            i += end;
        } else if rest.starts_with('"') {
            let mut j = 1;
            while j < rest.len() && !rest[j..].starts_with('"') {
                j += if rest[j..].starts_with('\\') {
                    2
                } else {
                    rest[j..].chars().next().map_or(1, char::len_utf8)
                };
            }
            let end = (j + 1).min(rest.len());
            out.push('"');
            out.push_str(&blanked(&rest[1..end.saturating_sub(1).max(1)]));
            out.push('"');
            i += end;
        } else if let Some(after) = rest.strip_prefix('\'') {
            // A char literal ('x', '\n', '\u{..}') and not a lifetime ('a).
            let lit_end = if let Some(escaped) = after.strip_prefix('\\') {
                escaped.find('\'').map(|e| e + 3)
            } else {
                after.chars().next().filter(|c| *c != '\'').and_then(|c| {
                    rest[1 + c.len_utf8()..]
                        .starts_with('\'')
                        .then_some(c.len_utf8() + 2)
                })
            };
            match lit_end {
                Some(n) => {
                    out.push_str(&blanked(&rest[..n]));
                    i += n;
                }
                None => {
                    out.push('\'');
                    i += 1;
                }
            }
        } else {
            let c = rest.chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

/// The shipped code of a file: the text without each `#[cfg(test)]` item (a `mod tests { .. }`
/// block or a single `use`/`fn`), so code after a mid-file test module still counts. Comments and
/// literals are blanked first, so a brace or `#[cfg(test)]` inside one is not read as code.
fn shipped(text: &str) -> String {
    let text = &blank(text);
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some(i) = rest.find("#[cfg(test)]") {
        out.push_str(&rest[..i]);
        let after = &rest[i + "#[cfg(test)]".len()..];
        let b = after.as_bytes();
        let mut k = 0;
        while k < b.len() && b[k] != b'{' && b[k] != b';' {
            k += 1;
        }
        if k < b.len() && b[k] == b'{' {
            let mut depth = 0;
            while k < b.len() {
                depth += (b[k] == b'{') as i32;
                depth -= (b[k] == b'}') as i32;
                k += 1;
                if depth == 0 {
                    break;
                }
            }
        } else {
            k = (k + 1).min(b.len());
        }
        rest = &after[k..];
    }
    out.push_str(rest);
    out
}

/// Removes the whitespace around `::` so `crate :: session` reads like `crate::session`.
fn tight(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == ':' && chars.peek() == Some(&':') {
            chars.next();
            while out.ends_with(char::is_whitespace) {
                out.pop();
            }
            out.push_str("::");
            while chars.peek().is_some_and(|c| c.is_whitespace()) {
                chars.next();
            }
        } else {
            out.push(c);
        }
    }
    out
}

// ---- reading imports -------------------------------------------------------------------------

fn ident(b: &[u8], mut i: usize) -> (String, usize) {
    let s = i;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
        i += 1;
    }
    (String::from_utf8_lossy(&b[s..i]).into(), i)
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// Parses one use-tree element at `i`, pushing (first, second) segment pairs; `first::{a, b}`
/// yields (first, a) and (first, b), and `self` is the module itself (second = None).
fn tree(b: &[u8], mut i: usize, out: &mut Vec<(String, Option<String>)>) -> usize {
    i = skip_ws(b, i);
    if i < b.len() && b[i] == b'{' {
        i += 1;
        loop {
            i = skip_ws(b, i);
            if i >= b.len() {
                return i;
            }
            if b[i] == b'}' {
                return i + 1;
            }
            if b[i] == b',' {
                i += 1;
                continue;
            }
            let next = tree(b, i, out);
            if next == i {
                return i + 1;
            }
            i = next;
        }
    }
    let (first, mut j) = ident(b, i);
    if first.is_empty() {
        return i + 1;
    }
    let mut second = None;
    let k = skip_ws(b, j);
    if b[k..].starts_with(b"::") {
        let m = skip_ws(b, k + 2);
        if m < b.len() && b[m] == b'{' {
            let mut inner = vec![];
            let end = tree(b, m, &mut inner);
            for (name, _) in inner {
                out.push((first.clone(), (name != "self").then_some(name)));
            }
            return end;
        }
        let (s, e) = ident(b, m);
        if !s.is_empty() {
            second = Some(s);
        }
        j = e;
    }
    out.push((first, second));
    // `path as alias`: the alias is not another path.
    let k = skip_ws(b, j);
    if b[k..].starts_with(b"as") && b.get(k + 2).is_some_and(|c| c.is_ascii_whitespace()) {
        let (_, e) = ident(b, skip_ws(b, k + 2));
        return e;
    }
    j
}

/// Whether the byte before `at` could be part of a longer path (`$crate::`, `foo_super::`).
fn glued(b: &[u8], at: usize) -> bool {
    at > 0 && (b[at - 1].is_ascii_alphanumeric() || b[at - 1] == b'_' || b[at - 1] == b'$')
}

/// The names the crate root goes by in a text: `crate`, plus `c` for `use crate as c;`,
/// `use crate::{self as c};` and `extern crate self as c;` (any spacing).
fn crate_roots(text: &str) -> Vec<String> {
    let b = text.as_bytes();
    let mut roots = vec!["crate".to_string()];
    let mut at = 0;
    while let Some(p) = text[at..].find("crate") {
        let start = at + p;
        let mut i = start + "crate".len();
        at = i;
        if glued(b, start) || (i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_')) {
            continue;
        }
        i = skip_ws(b, i);
        // `crate::{self as c}` and `extern crate self as c`
        if text[i..].starts_with("::{") {
            i = skip_ws(b, i + 3);
        }
        if text[i..].starts_with("self") {
            i = skip_ws(b, i + 4);
        }
        if text[i..].starts_with("as") && b.get(i + 2).is_some_and(|c| c.is_ascii_whitespace()) {
            let (alias, _) = ident(b, skip_ws(b, i + 2));
            if !alias.is_empty() && alias != "_" {
                roots.push(alias);
            }
        }
    }
    roots
}

/// The paths after each `crate::` of a source text (and after `c::` for a crate alias). A module
/// imported by itself (`use crate::runtime;`, `use crate::runtime as rt;`) is followed through its
/// later uses: `runtime::sessions::go()` names `runtime/sessions`.
fn crate_paths(text: &str) -> Vec<(String, Option<String>)> {
    let text = tight(text);
    let b = text.as_bytes();
    let mut out = vec![];
    for root in crate_roots(&text) {
        let needle = format!("{root}::");
        let mut at = 0;
        while let Some(p) = text[at..].find(&needle) {
            let start = at + p;
            at = start + needle.len();
            if !glued(b, start) && !(start > 0 && b[start - 1] == b':') {
                tree(b, at, &mut out);
            }
        }
    }
    // Module aliases: `crate::m;` / `crate::{m, ..}` (name m) and `m as a` (name a).
    let mut names: Vec<(String, String)> = vec![];
    for (first, second) in out.clone() {
        if second.is_none() {
            names.push((first.clone(), first.clone()));
            let mut at = 0;
            let needle = format!("{first} as ");
            while let Some(p) = text[at..].find(&needle) {
                let start = at + p;
                at = start + needle.len();
                let (alias, _) = ident(b, at);
                if !glued(b, start) && !alias.is_empty() && alias != "_" {
                    names.push((first.clone(), alias));
                }
            }
        }
    }
    for (module, name) in names {
        let needle = format!("{name}::");
        let mut at = 0;
        while let Some(p) = text[at..].find(&needle) {
            let start = at + p;
            at = start + needle.len();
            if glued(b, start) || (start > 0 && b[start - 1] == b':') {
                continue;
            }
            let (second, _) = ident(b, at);
            if !second.is_empty() {
                out.push((module.clone(), Some(second)));
            }
        }
    }
    out
}

/// The files a `super::` path of `file` names: `super::x` is the sibling module `x` of a plain
/// file (or of the parent of a `mod.rs`); a path that is not a sibling module names the parent
/// module's own file. `super::super::` climbs further.
fn super_targets(tree_files: &Tree, file: &str, text: &str) -> Vec<String> {
    let text = &tight(text);
    let b = text.as_bytes();
    let mut dir: Vec<&str> = file.split('/').collect();
    let name = dir.pop().unwrap();
    if name == "mod.rs" {
        dir.pop();
    }
    let mut out = vec![];
    let mut at = 0;
    while let Some(p) = text[at..].find("super::") {
        let start = at + p;
        let (mut end, mut up) = (start, 0);
        while text[end..].starts_with("super::") {
            up += 1;
            end += "super::".len();
        }
        at = end;
        if glued(b, start) || up > dir.len() + 1 {
            continue;
        }
        let base = dir[..dir.len() - (up - 1)].join("/");
        let mut names = vec![];
        tree(b, end, &mut names);
        for (n, second) in names {
            if base.is_empty() {
                // `super::super::runtime::sessions` from a depth-1 file names the crate root's
                // module, narrowed to the submodule like a `crate::` path.
                out.extend(crate_targets(tree_files, &n, second.as_deref()));
                continue;
            }
            let at = |leaf: &str| {
                if base.is_empty() {
                    leaf.to_string()
                } else {
                    format!("{base}/{leaf}")
                }
            };
            let sibling = [at(&format!("{n}.rs")), at(&format!("{n}/mod.rs"))];
            let hit = sibling.iter().find(|c| tree_files.contains_key(*c));
            out.push(hit.cloned().unwrap_or_else(|| at("mod.rs")));
        }
    }
    out.retain(|t| tree_files.contains_key(t) && t != file);
    out
}

/// The files `crate::first::second` names: the top-level file or directory, narrowed to the
/// submodule when there is one.
fn crate_targets(tree_files: &Tree, first: &str, second: Option<&str>) -> Vec<String> {
    let in_module: Vec<&String> = tree_files
        .keys()
        .filter(|f| f.split('/').next().map(|s| s.trim_end_matches(".rs")) == Some(first))
        .collect();
    if in_module.len() <= 1 {
        return in_module.into_iter().cloned().collect();
    }
    if let Some(s) = second {
        let hit: Vec<String> = in_module
            .iter()
            .filter(|f| {
                f.starts_with(&format!("{first}/{s}.")) || f.starts_with(&format!("{first}/{s}/"))
            })
            .map(|f| f.to_string())
            .collect();
        if !hit.is_empty() {
            return hit;
        }
    }
    let m = format!("{first}/mod.rs");
    if in_module.iter().any(|f| **f == m) {
        return vec![m];
    }
    vec![in_module[0].clone()]
}

/// Every (from file, to file) import of the tree, `crate::` and `super::` alike.
fn imports(t: &Tree) -> BTreeSet<(String, String)> {
    let mut v = BTreeSet::new();
    for (f, text) in t {
        let code = &shipped(text);
        for (first, second) in crate_paths(code) {
            for to in crate_targets(t, &first, second.as_deref()) {
                if &to != f {
                    v.insert((f.clone(), to));
                }
            }
        }
        for to in super_targets(t, f, code) {
            v.insert((f.clone(), to));
        }
    }
    v
}

// ---- the rules -------------------------------------------------------------------------------

fn owner_problems(o: &Ownership, t: &Tree) -> Vec<String> {
    let mut bad = vec![];
    for f in t.keys() {
        match o.domain_of(f) {
            None => bad.push(format!("{f}: no owner in ownership.txt")),
            Some(d) if d != "kernel" && !o.layers.iter().any(|l| l == d) => {
                bad.push(format!("{f}: unknown domain {d}"));
            }
            _ => {}
        }
    }
    for (p, _) in &o.prefixes {
        if !t.keys().any(|f| f == p || f.starts_with(&format!("{p}/"))) && p != "bin" {
            bad.push(format!("ownership.txt names {p}, which no longer exists"));
        }
    }
    // A file may not be given an owner that differs from its directory's owner: that would move a
    // file to another domain on paper only. `runtime/` is the one directory that holds files of
    // several owners (the kernel and the execution/workspace pieces of the runtime).
    for (p, d) in &o.prefixes {
        for (q, dq) in &o.prefixes {
            if p != q && p.starts_with(&format!("{q}/")) && d != dq && q != "runtime" {
                bad.push(format!(
                    "{p} is owned by {d} but its directory {q} by {dq}: move the file instead"
                ));
            }
        }
    }
    bad
}

/// The top-level module a source file belongs to: `terminal/engine.rs` -> `terminal`, `pty.rs` -> `pty`.
fn module_of_file(file: &str) -> &str {
    let first = file.split('/').next().unwrap_or(file);
    first.strip_suffix(".rs").unwrap_or(first)
}

/// What a debt line names for an imported file: its top-level module, or the file itself when the
/// module holds files of several owners (`runtime/` mixes the kernel with execution and workspace
/// pieces), so one listed import cannot cover a different owner's file in the same module.
fn debt_target(o: &Ownership, t: &Tree, to: &str) -> String {
    let module = module_of_file(to);
    let mut owners = BTreeSet::new();
    for f in t.keys().filter(|f| module_of_file(f) == module) {
        owners.insert(o.domain_of(f));
    }
    if owners.len() > 1 {
        to.to_string()
    } else {
        module.to_string()
    }
}

/// (violations not covered by debt, upward (file, imported module) pairs seen). Debt is tracked per
/// importing FILE and imported module, so a new upward import from a file not listed fails even when
/// its domain pair already has debt elsewhere. Imports to or from the kernel are
/// exempt here (every domain registers with it); the kernel's own reach is `kernel_problems`.
fn layer_problems(o: &Ownership, t: &Tree) -> (Vec<String>, BTreeSet<(String, String)>) {
    let (mut new, mut upward) = (vec![], BTreeSet::new());
    for (from, to) in imports(t) {
        let (Some(fd), Some(td)) = (o.domain_of(&from), o.domain_of(&to)) else {
            continue;
        };
        if fd == td || fd == "kernel" || td == "kernel" {
            continue;
        }
        if o.layer(td) > o.layer(fd) {
            let key = (from.clone(), debt_target(o, t, &to));
            upward.insert(key.clone());
            if !o.debt.contains(&key) {
                new.push(format!(
                    "{from} ({fd}) imports {to} ({td}), a higher layer; debt would be `debt {} {}`",
                    key.0, key.1
                ));
            }
        }
    }
    (new, upward)
}

/// The kernel, including the shells it contains (`runtime/state.rs`, `runtime/families.rs`,
/// `runtime/capability.rs`, ...), may route to any domain but must not import an adapter.
fn kernel_problems(o: &Ownership, t: &Tree) -> Vec<String> {
    imports(t)
        .into_iter()
        .filter(|(f, to)| o.domain_of(f) == Some("kernel") && o.domain_of(to) == Some("adapters"))
        .filter(|(f, to)| !o.kernel_debt.contains(&(f.clone(), to.clone())))
        .map(|(f, to)| format!("{f} (kernel) imports {to}, an adapter"))
        .collect()
}

fn adapter_problems(o: &Ownership, t: &Tree) -> Vec<String> {
    let internals = [
        "sessions",
        "model",
        "jobs",
        "work",
        "settings",
        "agents",
        "plugins",
        "requests",
        "approvals",
        "more",
        "rx",
        "sx",
        "ext",
        "screens",
        "pane_tree",
        "undo_closed",
    ];
    // Baseline: the server records connections in the state owner's `st.conns`.
    let allowed_st = ["server.rs"];
    let mut bad = vec![];
    for (f, text) in t.iter().filter(|(f, _)| o.domain_of(f) == Some("adapters")) {
        let code = &shipped(text);
        for name in internals {
            for pre in ["rt", "runtime", "self.rt"] {
                if code.contains(&format!("{pre}.{name}.lock"))
                    || code.contains(&format!("{pre}.{name}.get("))
                {
                    bad.push(format!("{f}: reaches {pre}.{name}"));
                }
            }
        }
        if !allowed_st.contains(&f.as_str()) && code.contains("rt.st.") {
            bad.push(format!("{f}: reaches rt.st"));
        }
    }
    bad
}

/// New files in a frozen catch-all directory, and files that are gone from the baseline.
fn frozen_problems(o: &Ownership, t: &Tree) -> Vec<String> {
    let mut bad = vec![];
    for f in t.keys() {
        let in_frozen = o
            .frozen_dirs
            .iter()
            .any(|d| f.starts_with(&format!("{d}/")));
        if in_frozen && !o.frozen_files.contains(f) {
            bad.push(format!("{f}: a new file in a frozen catch-all directory; put it in its owning domain's module"));
        }
    }
    for f in &o.frozen_files {
        if !t.contains_key(f) {
            bad.push(format!("{f} is gone: remove its frozen-file line"));
        }
    }
    bad
}

fn vague(n: &str) -> bool {
    matches!(
        n,
        "more" | "misc" | "util" | "utils" | "common" | "helpers" | "base" | "shared" | "extras"
    ) || [
        "_ext", "_more", "_extra", "_misc", "_util", "_utils", "_helpers",
    ]
    .iter()
    .any(|s| n.ends_with(s))
}

/// Existing catch-all names (F07 baseline): they may not gain siblings, and no other module may
/// take such a name.
fn catch_all_problems(t: &Tree) -> Vec<String> {
    let frozen_modules: [&str; 0] = [];
    let frozen_files = ["work/util.rs"];
    let mut bad = vec![];
    let mut top = BTreeSet::new();
    for f in t.keys() {
        top.insert(
            f.split('/')
                .next()
                .unwrap()
                .trim_end_matches(".rs")
                .to_string(),
        );
        let name = f.rsplit('/').next().unwrap().trim_end_matches(".rs");
        if f.contains('/') && vague(name) && !frozen_files.contains(&f.as_str()) && name != "mod" {
            bad.push(format!(
                "{f}: a vaguely named file; name it for what it owns"
            ));
        }
    }
    for m in &top {
        if vague(m) && !frozen_modules.contains(&m.as_str()) {
            bad.push(format!(
                "{m}: a new catch-all module; put the code in its owning domain"
            ));
        }
    }
    for m in frozen_modules {
        if !top.contains(m) {
            bad.push(format!("{m} is gone: remove it from the frozen list"));
        }
    }
    bad
}

// ---- the real tree ---------------------------------------------------------------------------

#[test]
fn every_source_file_has_one_owner_and_every_owner_line_is_alive() {
    let bad = owner_problems(&Ownership::parse(OWNERSHIP), &disk_tree());
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn imports_go_down_the_layer_order_and_upward_debt_only_shrinks() {
    let o = Ownership::parse(OWNERSHIP);
    let (new, upward) = layer_problems(&o, &disk_tree());
    assert!(
        new.is_empty(),
        "upward imports: fix them (call through the owner's entry point or an action) or, with a reason in the PR, add `debt <file> <target>` to ownership.txt:\n{}",
        new.join("\n")
    );
    let stale: Vec<_> = o.debt.difference(&upward).collect();
    assert!(
        stale.is_empty(),
        "debt that is paid: remove it from ownership.txt: {stale:?}"
    );
}

#[test]
fn the_kernel_and_its_catch_all_shells_do_not_import_adapters() {
    let o = Ownership::parse(OWNERSHIP);
    let t = disk_tree();
    let bad = kernel_problems(&o, &t);
    assert!(
        bad.is_empty(),
        "add `kernel-debt <from> <to>` only with a reason, or move the call: {bad:?}"
    );
    let live: BTreeSet<(String, String)> = imports(&t)
        .into_iter()
        .filter(|(f, to)| o.domain_of(f) == Some("kernel") && o.domain_of(to) == Some("adapters"))
        .collect();
    let stale: Vec<_> = o.kernel_debt.difference(&live).collect();
    assert!(
        stale.is_empty(),
        "kernel debt that is paid: remove it: {stale:?}"
    );
}

#[test]
fn the_layer_order_is_acyclic_so_domains_cannot_form_a_cycle_without_debt() {
    let o = Ownership::parse(OWNERSHIP);
    // The permitted edges are exactly "to a lower layer": a total order, so no cycle. The only
    // cycles are the ones through listed debt, which the layer test above caps.
    let mut seen = BTreeSet::new();
    for l in &o.layers {
        assert!(seen.insert(l), "{l} listed twice in layers");
    }
}

#[test]
fn adapters_use_the_runtime_through_its_entry_points_not_its_internals() {
    let bad = adapter_problems(&Ownership::parse(OWNERSHIP), &disk_tree());
    assert!(
        bad.is_empty(),
        "adapters must call Runtime::call, not read runtime state: {bad:?}"
    );
}

#[test]
fn catch_all_directories_get_no_new_files_and_no_new_catch_all_module_appears() {
    let (o, t) = (Ownership::parse(OWNERSHIP), disk_tree());
    let mut bad = frozen_problems(&o, &t);
    bad.extend(catch_all_problems(&t));
    assert!(bad.is_empty(), "{bad:?}");
}

/// Pack code reaches the raw runtime only through `PackCtx::as_runtime` / `as_runtime_arc`
/// (`src/packs/ctx.rs`). Each file under `packs/` may call them at most as often as listed here.
/// The list may only shrink: a file not listed has none, and an entry above the real count is
/// stale and must be lowered. Debt per file: (file, calls). Target: empty.
const AS_RUNTIME_DEBT: &[(&str, usize)] = &[
    ("packs/automation.rs", 2),
    ("packs/browser.rs", 2),
    ("packs/plugins.rs", 2),
    ("packs/remote.rs", 1),
    ("packs/review.rs", 1),
    ("packs/teamwork.rs", 3),
];

fn as_runtime_problems(debt: &[(&str, usize)], t: &Tree) -> Vec<String> {
    let mut bad = Vec::new();
    for (file, text) in t.iter().filter(|(f, _)| f.starts_with("packs/")) {
        if file == "packs/ctx.rs" {
            continue;
        }
        let code = tight(&shipped(text));
        let used = code.matches(".as_runtime(").count() + code.matches(".as_runtime_arc(").count();
        let allowed = debt.iter().find(|(f, _)| f == file).map_or(0, |(_, n)| *n);
        if used > allowed {
            bad.push(format!(
                "{file}: {used} as_runtime call(s), debt allows {allowed}; use a PackCtx method"
            ));
        } else if used < allowed {
            bad.push(format!(
                "{file}: debt lists {allowed}, only {used} left; lower it"
            ));
        }
    }
    bad
}

#[test]
fn pack_code_reaches_the_raw_runtime_only_through_counted_debt_that_only_shrinks() {
    let bad = as_runtime_problems(AS_RUNTIME_DEBT, &disk_tree());
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn mutation_a_new_pack_file_or_a_new_call_to_as_runtime_is_caught() {
    let t = mini(&[
        ("packs/new.rs", "fn f(c: &PackCtx) { c.as_runtime(); }"),
        (
            "packs/old.rs",
            "fn f(c: &PackCtx) { c.as_runtime_arc(); c.as_runtime(); }",
        ),
        ("packs/ctx.rs", "pub fn as_runtime(&self) {}"),
        (
            "packs/test_only.rs",
            "#[cfg(test)]\nmod t { fn f(c: &C) { c.as_runtime(); } }",
        ),
    ]);
    let bad = as_runtime_problems(&[("packs/old.rs", 1)], &t);
    assert!(bad.iter().any(|b| b.contains("packs/new.rs")), "{bad:?}");
    assert!(bad.iter().any(|b| b.contains("packs/old.rs")), "{bad:?}");
    assert!(
        !bad.iter()
            .any(|b| b.contains("ctx.rs") || b.contains("test_only")),
        "{bad:?}"
    );
    let stale = as_runtime_problems(&[("packs/old.rs", 5)], &mini(&[("packs/old.rs", "")]));
    assert!(stale.iter().any(|b| b.contains("lower it")), "{stale:?}");
}

/// What a `Runtime` field that once held pack state (some mixed with core state) still holds: the
/// field, the struct behind it (file and name) and every member of that struct with its type. The
/// lists may only shrink: a member that moves to its pack is taken off, and nothing is added,
/// renamed or given another type to hold more. A field that holds only core state may stay.
type HeldOnRuntime = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
);
const PACK_STATE_ON_RUNTIME: &[HeldOnRuntime] = &[
    // Shared by core's agents and Teamwork's tasks under one lock.
    (
        "ext",
        "agents/mod.rs",
        "Ext",
        &["inner: Mutex<Inner>", "pump: std::sync::atomic::AtomicBool"],
    ),
    (
        "ext",
        "agents/mod.rs",
        "Inner",
        &[
            "per: HashMap<String, Per>",
            "mail: HashMap<String, VecDeque<Mail>>",
            "next_mail: u64",
            "tasks: HashMap<String, Task>",
            "next_task: u64",
            "orch: task::OrchState",
            "fans: HashMap<String, Fan>",
            "comments: HashMap<(String, String), Vec<Comment>>",
            "next_comment: u64",
            "plans: HashMap<String, Plan>",
            "next_plan: u64",
            "manifest: manifest::Store",
            "pane_parent: HashMap<String, String>",
            "subagents: crate::activity::Subs",
            "observed: HashMap<String, crate::activity::Obs>",
            "approvals: approval::Routes",
            "probes: HashMap<String, Option<String>>",
        ],
    ),
    // Core's own file, live state, and all six files as `StoreFile` (no pack type).
    (
        "more",
        "runtime/families.rs",
        "State",
        &[
            "dir: Option<PathBuf>",
            "marker: Mutex<crate::store_schema::StoreStatus>",
            "core: Arc<Pack<CoreData>>",
            "files: [Arc<dyn StoreFile>; 6]",
            "power: crate::power::KeepAwake",
            "live: Mutex<integ::Live>",
            "rlive: Mutex<remote::Live>",
            "observed: std::sync::RwLock<std::collections::HashMap<String, &'static str>>",
            "history_gate: Mutex<()>",
            "history_epoch: std::sync::atomic::AtomicU64",
        ],
    ),
    (
        "sx",
        "runtime/scripting.rs",
        "State",
        &[
            "dir: Option<PathBuf>",
            "buffers: Mutex<paste::Buffers>",
            "modes: Mutex<HashMap<String, copymode::CopyMode>>",
            "recorders: Mutex<HashMap<String, Rec>>",
            "captures: Mutex<HashMap<String, capture::Active>>",
            "config_keys: crate::lockrank::Ranked<BTreeMap<String, (String, usize)>>",
            "workspace_colors: Mutex<BTreeMap<String, String>>",
            "environments: Mutex<BTreeMap<String, crate::remote::environments::Spec>>",
            "config_stamp: Mutex<Option<(String, u128, u64, u64)>>",
            "config_keys_pending: Mutex<bool>",
            "config_issues: Mutex<Vec<Value>>",
            "started: Instant",
            "shutdown: Mutex<Option<Hook>>",
        ],
    ),
];

/// The members of `struct <name>` in `text`, each as `member: Type` with no visibility, attributes
/// or line breaks.
fn struct_members(text: &str, name: &str) -> Vec<String> {
    let code = blank(text);
    let head = format!("struct {name} {{");
    let Some((_, rest)) = code.split_once(&head) else {
        return vec![];
    };
    let (mut out, mut one, mut depth, mut prev) = (vec![], String::new(), 0i32, ' ');
    for c in rest.chars() {
        match c {
            '}' if depth == 0 => break,
            ',' if depth == 0 => out.push(std::mem::take(&mut one)),
            _ => {
                match c {
                    '(' | '[' | '{' | '<' => depth += 1,
                    ')' | ']' | '}' => depth -= 1,
                    // `->` closes nothing.
                    '>' if prev != '-' => depth -= 1,
                    _ => {}
                }
                one.push(c);
            }
        }
        prev = c;
    }
    out.push(one);
    out.iter()
        .map(|m| {
            let mut m = m.trim();
            while let Some(rest) = m.strip_prefix("#[") {
                m = rest.split_once(']').map_or("", |(_, r)| r).trim_start();
            }
            if let Some(rest) = m.strip_prefix("pub") {
                m = rest.trim_start();
                if let Some(rest) = m.strip_prefix('(') {
                    m = rest.split_once(')').map_or("", |(_, r)| r);
                }
            }
            // Wrapped by rustfmt or on one line: the same member.
            let one = m.split_whitespace().collect::<Vec<_>>().join(" ");
            one.replace("< ", "<").replace(", >", ">")
        })
        .filter(|m| !m.is_empty())
        .collect()
}

/// Differences between what `listed` allows and what the tree has.
fn held_on_runtime_problems(listed: &[HeldOnRuntime], t: &Tree) -> Vec<String> {
    let mut bad = vec![];
    let found = pack_fields_on_runtime(&t["runtime/mod.rs"]);
    let fields: BTreeSet<String> = listed.iter().map(|(f, ..)| f.to_string()).collect();
    for f in found.difference(&fields) {
        bad.push(format!(
            "Runtime.{f}: new pack state on Runtime; give it to its pack"
        ));
    }
    for f in fields.difference(&found) {
        bad.push(format!(
            "Runtime.{f} is gone or renamed: take it off the list"
        ));
    }
    for (field, file, name, members) in listed {
        let have = struct_members(t.get(*file).map_or("", |s| s.as_str()), name);
        for m in have.iter().filter(|m| !members.contains(&m.as_str())) {
            bad.push(format!(
                "Runtime.{field}: {name} in {file} holds `{m}`, which is not listed; state a pack owns belongs in the pack"
            ));
        }
        for m in members.iter().filter(|m| !have.iter().any(|h| h == *m)) {
            bad.push(format!(
                "Runtime.{field}: `{m}` is no longer in {name} ({file}); take it off the list"
            ));
        }
    }
    bad
}

/// Field names of `struct Runtime` whose type comes from a pack's own module.
fn pack_fields_on_runtime(text: &str) -> BTreeSet<String> {
    const PACK_MODULES: [&str; 5] = [
        "crate::agents::Ext",
        "crate::usage::",
        "crate::runtime::families::",
        "crate::runtime::scripting::",
        "crate::packs::",
    ];
    // `blank`, not `shipped`: a `#[cfg(test)]` field has no body for `shipped` to stop at.
    let code = blank(text);
    let body = code
        .split_once("pub struct Runtime {")
        .map(|(_, rest)| rest.split_once("\n}").map_or(rest, |(b, _)| b))
        .unwrap_or_default();
    body.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with("//"))
        .filter(|l| PACK_MODULES.iter().any(|m| l.contains(m)))
        .filter(|l| !l.contains("PackRegistry"))
        .filter_map(|l| l.split_once(':'))
        .map(|(name, _)| name.rsplit(' ').next().unwrap_or(name).to_string())
        .collect()
}

#[test]
fn pack_state_on_runtime_is_a_listed_debt_that_only_shrinks() {
    let bad = held_on_runtime_problems(PACK_STATE_ON_RUNTIME, &disk_tree());
    assert!(bad.is_empty(), "pack state on Runtime: {bad:#?}");
}

#[test]
fn mutation_a_new_renamed_or_widened_member_of_a_field_left_on_runtime_is_caught() {
    const LISTED: &[HeldOnRuntime] = &[(
        "more",
        "runtime/families.rs",
        "State",
        &[
            "core: Arc<Pack<CoreData>>",
            "live: Mutex<HashMap<String, u8>>",
        ],
    )];
    let check = |field: &str, body: &str| {
        let t = mini(&[
            (
                "runtime/mod.rs",
                &format!(
                    "pub struct Runtime {{\n    pub(crate) {field}: Arc<crate::runtime::families::State>,\n}}\n"
                ),
            ),
            (
                "runtime/families.rs",
                &format!("pub struct State {{\n{body}}}\n"),
            ),
        ]);
        held_on_runtime_problems(LISTED, &t)
    };
    let core = "    /// Core's, not a pack's.\n    pub(crate) core: Arc<Pack<CoreData>>,\n";
    let live =
        "    #[allow(dead_code)]\n    pub live: Mutex<\n        HashMap<String, u8>,\n    >,\n";
    // Formatting, comments, attributes and visibility are not changes.
    let ok = check("more", &format!("{core}{live}"));
    assert!(ok.is_empty(), "{ok:?}");
    // A pack's file put back beside core's.
    let added = check(
        "more",
        &format!(
            "{core}    live: Mutex<HashMap<String, u8>>,\n    review: Arc<Pack<ReviewData>>,\n"
        ),
    );
    assert!(
        added
            .iter()
            .any(|b| b.contains("review: Arc<Pack<ReviewData>>")),
        "{added:?}"
    );
    // The same data under another name, or the same name holding more.
    let renamed = check(
        "more",
        &format!("{core}    leases: Mutex<HashMap<String, u8>>,\n"),
    );
    assert_eq!(renamed.len(), 2, "{renamed:?}");
    let widened = check(
        "more",
        &format!("{core}    live: Mutex<(HashMap<String, u8>, Leases)>,\n"),
    );
    assert_eq!(widened.len(), 2, "{widened:?}");
    // The field on Runtime under another name.
    let field = check(
        "store",
        &format!("{core}    live: Mutex<HashMap<String, u8>>,\n"),
    );
    assert_eq!(field.len(), 2, "{field:?}");
}

#[test]
fn mutation_a_new_pack_field_on_runtime_is_caught() {
    let found = pack_fields_on_runtime(
        "pub struct Runtime {\n    #[cfg(test)]\n    hold: bool,\n    pub(crate) usage: crate::usage::Usage,\n    name: String,\n}\n",
    );
    assert_eq!(found, BTreeSet::from(["usage".to_string()]));
}

// ---- mutation tests: each rule must fail on a tree built to break it -------------------------

fn mini(files: &[(&str, &str)]) -> Tree {
    files
        .iter()
        .map(|(f, t)| (f.to_string(), t.to_string()))
        .collect()
}

const MINI_OWNERS: &str = "
pty.rs execution
session.rs terminal
more/dispatch.rs agents
more/restore.rs persistence
more/mod.rs kernel
state_ext/mod.rs kernel
server.rs adapters
runtime/mod.rs kernel
layers platform execution agents terminal persistence adapters
frozen-dirs more state_ext
frozen-file more/dispatch.rs
frozen-file more/restore.rs
frozen-file more/mod.rs
frozen-file state_ext/mod.rs
";

#[test]
fn the_import_scanner_reads_brace_groups_and_ignores_macro_variables() {
    let t = "use crate::{access::{self, Caller}, proto::ErrorBody, runtime::err};\nlet _ = crate::pool::submit(f);\n$crate::hidden::x;";
    let names: Vec<_> = crate_paths(t)
        .iter()
        .map(|(a, b)| format!("{a}/{}", b.clone().unwrap_or_default()))
        .collect();
    for want in [
        "access/",
        "access/Caller",
        "proto/ErrorBody",
        "runtime/err",
        "pool/submit",
    ] {
        assert!(names.iter().any(|n| n == want), "{want} in {names:?}");
    }
    assert!(!names.iter().any(|n| n.starts_with("hidden")), "{names:?}");
}

#[test]
fn mutation_a_crate_import_up_the_layers_is_caught() {
    let o = Ownership::parse(MINI_OWNERS);
    let t = mini(&[
        ("pty.rs", "use crate::session::Session;"),
        ("session.rs", ""),
    ]);
    // pty is not in MINI_OWNERS layers' reach: it is execution, below terminal.
    let (new, _) = layer_problems(&o, &t);
    assert_eq!(new.len(), 1, "{new:?}");
}

#[test]
fn mutation_debt_is_per_file_so_a_clean_file_cannot_join_an_existing_domain_pair() {
    // The real-tree case: agents/meta.rs already imports terminal, agents/manifest.rs did not.
    let o = Ownership::parse(&format!(
        "{MINI_OWNERS}\nagents/meta.rs agents\nagents/manifest.rs agents\nterminal/capture.rs terminal\n\
         debt agents/meta.rs terminal\n"
    ));
    let listed = mini(&[
        ("agents/meta.rs", "use crate::terminal::capture;"),
        ("agents/manifest.rs", "fn clean() {}"),
        ("terminal/capture.rs", ""),
    ]);
    let (new, upward) = layer_problems(&o, &listed);
    assert!(new.is_empty(), "{new:?}");
    assert_eq!(upward.len(), 1);
    // Mutation: add `use crate::session::Session` to the previously clean file. The pair
    // agents -> terminal is already debt, but this file is not listed, so it must fail.
    let mutated = mini(&[
        ("agents/meta.rs", "use crate::terminal::capture;"),
        ("agents/manifest.rs", "use crate::session::Session;"),
        ("terminal/capture.rs", ""),
        ("session.rs", ""),
    ]);
    let (new, _) = layer_problems(&o, &mutated);
    assert_eq!(new.len(), 1, "{new:?}");
    assert!(new[0].starts_with("agents/manifest.rs "), "{new:?}");
    // Another module imported by the listed file is new debt too.
    let more = mini(&[
        (
            "agents/meta.rs",
            "use crate::terminal::capture; use crate::session::Session;",
        ),
        ("terminal/capture.rs", ""),
        ("session.rs", ""),
    ]);
    assert_eq!(layer_problems(&o, &more).0.len(), 1);
    // Paying the debt makes the entry stale (the real test then demands its removal).
    let paid = mini(&[("agents/meta.rs", "fn f() {}"), ("terminal/capture.rs", "")]);
    let (_, upward) = layer_problems(&o, &paid);
    assert!(o.debt.difference(&upward).count() == 1);
}

#[test]
fn mutation_debt_on_a_mixed_owner_directory_names_the_file_not_the_module() {
    // runtime/ holds files of several owners: listing work/tools.rs -> runtime/lifecycle.rs
    // (execution) must not let it import runtime/sessions.rs (workspace) too.
    let owners = "
work/tools.rs work
runtime/lifecycle.rs execution
runtime/sessions.rs workspace
runtime/mod.rs kernel
layers platform work execution workspace
debt work/tools.rs runtime/lifecycle.rs
";
    let o = Ownership::parse(owners);
    let ok = mini(&[
        ("work/tools.rs", "use crate::runtime::lifecycle::Go;"),
        ("runtime/lifecycle.rs", ""),
        ("runtime/sessions.rs", ""),
        ("runtime/mod.rs", ""),
    ]);
    assert!(layer_problems(&o, &ok).0.is_empty());
    let mutated = mini(&[
        (
            "work/tools.rs",
            "use crate::runtime::lifecycle::Go;\nuse crate::runtime::sessions::Foo;",
        ),
        ("runtime/lifecycle.rs", ""),
        ("runtime/sessions.rs", ""),
        ("runtime/mod.rs", ""),
    ]);
    let (new, _) = layer_problems(&o, &mutated);
    assert_eq!(new.len(), 1, "{new:?}");
    assert!(new[0].contains("runtime/sessions.rs"), "{new:?}");
    // The layers put execution and workspace above work, so the debt line is consulted: a
    // module-wide line (`debt work/tools.rs runtime`) names no file of runtime/, so it covers none.
    let wide = Ownership::parse(&owners.replace("runtime/lifecycle.rs\n", "runtime\n"));
    let (new, _) = layer_problems(&wide, &mutated);
    assert_eq!(
        new.len(),
        2,
        "a module-wide debt line covers neither file: {new:?}"
    );
    // `super::super::` from a depth-1 file reaches the crate root's runtime/sessions.rs, not mod.rs.
    let up = mini(&[
        ("work/tools.rs", "use super::super::runtime::sessions::Foo;"),
        ("runtime/lifecycle.rs", ""),
        ("runtime/sessions.rs", ""),
        ("runtime/mod.rs", ""),
    ]);
    let (new, _) = layer_problems(&o, &up);
    assert_eq!(new.len(), 1, "{new:?}");
    assert!(new[0].contains("runtime/sessions.rs"), "{new:?}");
}

#[test]
fn mutation_module_aliases_and_literals_do_not_hide_an_upward_import() {
    let owners = "
work/tools.rs work
runtime/sessions.rs workspace
runtime/mod.rs kernel
layers platform work workspace
";
    let o = Ownership::parse(owners);
    let flagged = |text: &str| {
        let t = mini(&[
            ("work/tools.rs", text),
            ("runtime/sessions.rs", ""),
            ("runtime/mod.rs", ""),
        ]);
        layer_problems(&o, &t).0.len()
    };
    assert_eq!(flagged("use crate::runtime::sessions::Foo;"), 1, "baseline");
    assert_eq!(
        flagged("use crate::runtime;\nfn f() { runtime::sessions::go(); }"),
        1,
        "module import"
    );
    assert_eq!(
        flagged("use crate::runtime as rt;\nfn f() { rt::sessions::go(); }"),
        1,
        "module alias"
    );
    assert_eq!(
        flagged("use crate::{runtime as rt};\nfn f() { rt::sessions::go(); }"),
        1,
        "grouped alias"
    );
    assert_eq!(
        flagged("use crate::{self as c};\nfn f() { c::runtime::sessions::go(); }"),
        1,
        "self alias"
    );
    assert_eq!(
        flagged("use crate\n as c;\nfn f() { c::runtime::sessions::go(); }"),
        1,
        "alias across a newline"
    );
    assert_eq!(
        flagged("extern crate self as c;\nfn f() { c::runtime::sessions::go(); }"),
        1,
        "extern crate self"
    );
    // Something that merely ends in the module name is not the module.
    assert_eq!(flagged("fn f() { other::runtime::sessions::go(); }"), 0);
    // A brace or `#[cfg(test)]` inside a comment, string or char literal is not code: shipped
    // code after it still counts, and a real test item is still dropped.
    assert_eq!(
        flagged("// #[cfg(test)]\nuse crate::runtime::sessions::Foo;"),
        1,
        "comment"
    );
    assert_eq!(
        flagged("const A: &str = \"{ #[cfg(test)]\";\nuse crate::runtime::sessions::Foo;"),
        1,
        "string"
    );
    assert_eq!(
        flagged("const C: char = '{';\nuse crate::runtime::sessions::Foo;"),
        1,
        "char literal"
    );
    assert_eq!(
        flagged("#[cfg(test)]\nmod t { const C: char = '}'; }\nuse crate::runtime::sessions::Foo;"),
        1
    );
    assert_eq!(
        flagged("#[cfg(test)]\nuse crate::runtime::sessions::Foo;"),
        0,
        "a test-only import"
    );
}

#[test]
fn mutation_the_scanner_sees_super_super_aliases_spacing_and_code_after_a_test_module() {
    let o = Ownership::parse(MINI_OWNERS);
    let up = |text: &str| {
        let t = mini(&[
            ("more/dispatch.rs", text),
            ("more/restore.rs", ""),
            ("more/mod.rs", ""),
            ("session.rs", ""),
        ]);
        layer_problems(&o, &t).0.len()
    };
    // dispatch.rs (agents) importing session.rs (terminal) is upward.
    assert_eq!(up("use crate::session::Session;"), 1, "baseline");
    assert_eq!(
        up("use super::super::session::Session;"),
        1,
        "super::super reaches the crate root"
    );
    assert_eq!(up("use crate :: session :: Session;"), 1, "spaced path");
    assert_eq!(
        up("use crate as c;\nfn f() { c::session::go(); }"),
        1,
        "alias of crate"
    );
    assert_eq!(
        up("#[cfg(test)]\nmod tests { fn t() {} }\nuse crate::session::Session;"),
        1,
        "shipped code after a mid-file test module"
    );
    assert_eq!(
        up("#[cfg(test)]\nuse crate::session::Session;\nfn f() {}"),
        0,
        "a test-only import is not shipped"
    );
    assert_eq!(
        up("fn f() {}\n#[cfg(test)]\nmod tests { use crate::session::Session; }"),
        0
    );
}

#[test]
fn mutation_a_super_import_up_the_layers_is_caught() {
    let o = Ownership::parse(MINI_OWNERS);
    let t = mini(&[
        ("more/dispatch.rs", "use super::restore;"),
        ("more/restore.rs", ""),
        ("more/mod.rs", ""),
    ]);
    let (new, _) = layer_problems(&o, &t);
    assert_eq!(new.len(), 1, "agents -> persistence by `super::`: {new:?}");
    // And the grouped and chained forms resolve too.
    let t = mini(&[
        ("more/dispatch.rs", "use super::{restore, other};"),
        ("more/restore.rs", ""),
        ("more/mod.rs", ""),
    ]);
    assert_eq!(layer_problems(&o, &t).0.len(), 1);
    let t = mini(&[
        ("more/dispatch.rs", "fn f() { super::restore::go(); }"),
        ("more/restore.rs", ""),
        ("more/mod.rs", ""),
    ]);
    assert_eq!(layer_problems(&o, &t).0.len(), 1);
}

#[test]
fn mutation_a_new_file_in_a_frozen_directory_is_caught_even_with_an_owner_line() {
    let o = Ownership::parse(&format!("{MINI_OWNERS}\nmore/newcap.rs agents\n"));
    let t = mini(&[
        ("more/dispatch.rs", ""),
        ("more/restore.rs", ""),
        ("more/mod.rs", ""),
        ("state_ext/mod.rs", ""),
        ("more/newcap.rs", ""),
    ]);
    let bad = frozen_problems(&o, &t);
    assert!(bad.iter().any(|b| b.contains("more/newcap.rs")), "{bad:?}");
}

#[test]
fn mutation_a_kernel_shell_importing_an_adapter_is_caught() {
    let o = Ownership::parse(MINI_OWNERS);
    let t = mini(&[
        ("state_ext/mod.rs", "use crate::server;"),
        ("server.rs", ""),
    ]);
    assert_eq!(kernel_problems(&o, &t).len(), 1);
    let t = mini(&[
        ("more/mod.rs", "fn f() { crate::server::x(); }"),
        ("server.rs", ""),
    ]);
    assert_eq!(kernel_problems(&o, &t).len(), 1);
}

#[test]
fn mutation_an_adapter_reading_runtime_state_is_caught() {
    let o = Ownership::parse(MINI_OWNERS);
    let t = mini(&[("server.rs", "fn f(rt: &Runtime) { rt.sessions.locked(); }")]);
    assert_eq!(adapter_problems(&o, &t).len(), 1);
}

#[test]
fn mutation_an_unowned_file_and_a_new_catch_all_module_are_caught() {
    let o = Ownership::parse(MINI_OWNERS);
    let t = mini(&[("brand_new.rs", "")]);
    assert!(
        owner_problems(&o, &t)
            .iter()
            .any(|b| b.contains("brand_new.rs"))
    );
    let t = mini(&[("helpers.rs", ""), ("thing_ext/a.rs", "")]);
    let bad = catch_all_problems(&t);
    assert!(bad.iter().any(|b| b.starts_with("helpers")), "{bad:?}");
    assert!(bad.iter().any(|b| b.starts_with("thing_ext")), "{bad:?}");
}

#[test]
fn mutation_a_new_file_under_runtime_needs_an_owner_line() {
    // `runtime/` mixes kernel files with execution and workspace files, so it is not owned as a
    // directory: a new file there is unowned until someone lists it.
    let o = Ownership::parse(OWNERSHIP);
    let mut t = disk_tree();
    t.insert(
        "runtime/newcap.rs".into(),
        "use crate::workspace::views;\nuse crate::agents::ops;\n".into(),
    );
    let bad = owner_problems(&o, &t);
    assert!(
        bad.iter().any(|b| b.contains("runtime/newcap.rs")),
        "{bad:?}"
    );
}

#[test]
fn mutation_a_file_owner_that_contradicts_its_directory_is_caught() {
    let o = Ownership::parse(
        "agents agents\nagents/flow.rs events\nruntime/a.rs kernel\nruntime/b.rs execution\nlayers agents events\n",
    );
    let t = mini(&[
        ("agents/flow.rs", ""),
        ("runtime/a.rs", ""),
        ("runtime/b.rs", ""),
    ]);
    let bad = owner_problems(&o, &t);
    assert!(bad.iter().any(|b| b.contains("agents/flow.rs")), "{bad:?}");
    // The real map has no such override (and `runtime/` mixes owners on purpose).
    let real = owner_problems(&Ownership::parse(OWNERSHIP), &disk_tree());
    assert!(real.is_empty(), "{real:?}");
}
