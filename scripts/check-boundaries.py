#!/usr/bin/env python3
"""Dependency-direction rules from docs/architecture.md, checked on source text (no build).

  1. seyal-core never names seyal-term (manifest or source).
  2. seyal-term reaches seyal-core only through the EXACT paths listed in EMBEDDED (the
     in-process runtime, allowed only because of the embedded adapter and cfg-gated by the
     `embedded` feature); a whole module, a glob or an unreadable group is an error. The client slice (wire contract, client, screen types and follower)
     is reached through seyal-client and seyal-protocol, never seyal-core.
  3. Entry points named in docs/architecture.md exist (file and symbol).
  4. The VT library is named only in crates/seyal-core/src/engine/vt, the PTY library only in
     crates/seyal-core/src/{pty,childenv}.rs.
  6. seyal-client (typed client) depends on seyal-protocol only among Seyal crates and names
     neither seyal-core nor seyal-term.
  5. seyal-protocol (the wire contract) depends on no other Seyal crate and names no transport
     (sockets, network) and no authority type (callers, scopes): those stay in the service.

Run: python3 -I scripts/check-boundaries.py [--self-test]
"""
import pathlib
import re
import sys
import tempfile

# The client slice lives in seyal-client / seyal-protocol now; seyal-term names only the in-process
# runtime of seyal-core (the embedded adapter), and only under the `embedded` feature. The allowlist
# holds EXACT paths (not module prefixes): a new item such as `runtime::state::State` fails until it
# is listed here with a reason in the PR.
EMBEDDED = {
    "daemon::run",
    "integrations::Outcome::Failed",
    "integrations::Outcome::Registered",
    # The app registers its own launch command; Core resolves it to an absolute path (#512).
    "integrations::app_launch",
    "integrations::ensure_registered_from_projection",
    "integrations::mcp_stdio",
    # The embedded service preflights live handoff compatibility before taking the state claim.
    "daemon::preflight_adoption",
    # `seyal-term --service` caps the allocator's arenas first in main, as `seyald` does.
    "platform::limit_allocator_arenas",
    "runtime::ActionSpec",
    # The embedded Term panic recorder uses the same loaded mask as Core.
    "redact::install_panic_hook",
    "redact::panic_literals_loaded",
    "redact::scrub_panic_text",
    "runtime::Runtime",
    "server::serve",
    "server::serve_new",
    "server::serve_with",
    "session::Session",
    "seyalctl::run",
}
CONFINED = {  # token -> path prefixes allowed to name it
    "libghostty_vt": ("crates/seyal-core/src/engine/vt/",),
    "portable_pty": ("crates/seyal-core/src/pty.rs", "crates/seyal-core/src/childenv.rs"),
}
PROTOCOL_FORBIDDEN = [  # token -> why the contract crate must not contain it
    (r"\bseyal_(core|term|client)\b", "names another Seyal crate"),
    (r"\bUnix(Stream|Listener)\b|std::os::unix|\bTcp(Stream|Listener)\b|std::net\b", "names a transport"),
    (r"std::(thread|process|fs|net)\b|\bstd::\{[^}]*\b(thread|process|fs|net)\b", "touches threads, processes, files or the network"),
    (r"\bCaller\b|\bscopes?\b", "names an authority decision"),
]
HEAD = re.compile(r"\bseyal_core\b(?!\s*::)")


def paths_after(text, at):
    """Every `a::b` path of the use-tree or expression path starting at `at` (after `seyal_core::`)."""
    def tree(i, prefix):
        while i < len(text) and text[i].isspace():
            i += 1
        if i < len(text) and text[i] == "{":
            out, i = [], i + 1
            while True:
                while i < len(text) and (text[i].isspace() or text[i] == ","):
                    i += 1
                if i >= len(text):
                    return out + [prefix + "?"], i
                if text[i] == "}":
                    return out, i + 1
                got, i = tree(i, prefix)
                out += got
        if i >= len(text):
            return [], i
        m = re.compile(r"[A-Za-z0-9_]+(?:\s*::\s*[A-Za-z0-9_]+)*").match(text, i)
        if not m:
            # A glob (`*`) or anything else this reader cannot resolve is reported as a path of its
            # own, so it never passes silently and never stalls the reader.
            return [prefix + (text[i] if text[i] == "*" else "?")], i + 1
        path, i = prefix + re.sub(r"\s+", "", m.group()), m.end()
        glob = re.compile(r"\s*::\s*\*").match(text, i)
        if glob:
            return [path + "::*"], glob.end()
        alias = re.compile(r"\s+as\s+[A-Za-z0-9_]+").match(text, i)  # `path as Name`: the name is not a path
        if alias:
            i = alias.end()
        rest = re.compile(r"\s*::\s*\{").match(text, i)
        if rest:
            return tree(rest.end() - 1, path + "::")
        return [path], i

    return tree(at, "")[0]


def term_uses(text):
    """Every full `seyal_core::` path the text names (without the crate prefix)."""
    paths = set()
    for m in re.finditer(r"\bseyal_core\s*::\s*", text):
        for p in paths_after(text, m.end()):
            paths.add(p)
    return paths


def check(root):
    errors = []
    rel = lambda p: p.relative_to(root).as_posix()
    for m in [root / "crates/seyal-core/Cargo.toml"]:
        # The shared siblings: the contract, the typed client and the browser engine.
        text = m.read_text() if m.exists() else ""
        for shared in ("seyal-protocol", "seyal-client", "seyal-browser"):
            text = re.sub(rf'{shared}\s*=\s*\{{\s*path\s*=\s*"\.\./{shared}"\s*(,\s*optional\s*=\s*true\s*)?\}}', "", text)
        if re.search(r"seyal-term|\.\./", text):
            errors.append(f"{rel(m)}: core manifest names seyal-term or a sibling path other than seyal-protocol, seyal-client and seyal-browser")
    cl = root / "crates/seyal-client"
    if (cl / "Cargo.toml").exists():
        deps = re.sub(r"seyal-protocol\s*=\s*\{\s*path\s*=\s*[\"']\.\./seyal-protocol[\"']\s*\}", "", (cl / "Cargo.toml").read_text())
        if re.search(r"seyal-(core|term)|path\s*=", deps):
            errors.append("crates/seyal-client/Cargo.toml: the client depends on a Seyal crate other than seyal-protocol")
    for p in sorted((cl / "src").rglob("*.rs")) if cl.exists() else []:
        if re.search(r"\bseyal_(core|term)\b", re.sub(r"//[^\n]*", "", p.read_text())):
            errors.append(f"{rel(p)}: seyal-client names seyal-core or seyal-term")
    # The browser engine depends on no Seyal crate: the runtime embeds it, never the reverse.
    br = root / "crates/seyal-browser"
    if (br / "Cargo.toml").exists() and re.search(r"seyal-(core|term|client|protocol)|path\s*=", (br / "Cargo.toml").read_text()):
        errors.append("crates/seyal-browser/Cargo.toml: the browser engine depends on a Seyal crate or a path")
    for p in sorted((br / "src").rglob("*.rs")) if br.exists() else []:
        if re.search(r"\bseyal_(core|term|client|protocol)\b", re.sub(r"//[^\n]*", "", p.read_text())):
            errors.append(f"{rel(p)}: seyal-browser names another Seyal crate")
    proto = root / "crates/seyal-protocol"
    if (proto / "Cargo.toml").exists() and re.search(r"seyal-(core|term|client)|path\s*=", (proto / "Cargo.toml").read_text()):
        errors.append("crates/seyal-protocol/Cargo.toml: the contract crate depends on a Seyal crate or a path")
    for p in sorted([*(proto / "src").rglob("*.rs"), *proto.glob("build.rs")]):
        if "target" in p.parts:
            continue
        code = re.sub(r"//[^\n]*", "", p.read_text())  # prose may mention scopes; code may not
        for pattern, why in PROTOCOL_FORBIDDEN:
            if re.search(pattern, code):
                errors.append(f"{rel(p)}: seyal-protocol {why}")
    for p in sorted((root / "crates/seyal-core").rglob("*.rs")):
        if "target" in p.parts:
            continue
        if re.search(r"\bseyal_term\b", p.read_text()):
            errors.append(f"{rel(p)}: core names seyal-term")
    used = set()
    for path in sorted(EMBEDDED):
        if "::" not in path:
            errors.append(f"scripts/check-boundaries.py: EMBEDDED entry {path!r} names a whole module; list exact items")
    if True:
        for p in sorted(q for q in (root / "crates/seyal-term").rglob("*.rs") if "target" not in q.parts):
            text = p.read_text()
            if HEAD.search(text):
                errors.append(f"{rel(p)}: bare `seyal_core` use; name the module path")
            for path in sorted(term_uses(text) - EMBEDDED):
                errors.append(
                    f"{rel(p)}: seyal-term uses seyal_core::{path}, which is not an allowed boundary "
                    f"path (embedded adapter only, exact paths in EMBEDDED); use seyal-client / seyal-protocol for the rest"
                )
            used |= term_uses(text)
    if (root / "crates/seyal-term/src").is_dir() and (root / "crates/seyal-core/ownership.txt").exists():  # the real tree only
        for path in sorted(EMBEDDED - used):
            errors.append(f"scripts/check-boundaries.py: EMBEDDED lists seyal_core::{path}, which seyal-term no longer uses; remove it")
    doc = root / "docs/architecture.md"
    if doc.exists():
        for line in doc.read_text().splitlines():
            m = re.match(r"\| `([^`]+\.rs)` \| `([^`]+)` \|$", line)
            if not m:
                continue
            f = root / m.group(1)
            sym = m.group(2).split("::")[-1]
            if not f.is_file():
                errors.append(f"docs/architecture.md: {m.group(1)} does not exist")
            elif not re.search(r"(?:\b(?:fn|struct|const|enum|trait|type|static)\s+" + re.escape(sym) + r"(?![A-Za-z0-9_])|" + re.escape(sym) + r" =>)", f.read_text()):
                errors.append(f"docs/architecture.md: {sym} not found in {m.group(1)}")
    errors += runtime_note_errors(root)
    for token, prefixes in CONFINED.items():
        for p in sorted((root / "crates/seyal-core").rglob("*.rs")):
            if "target" in p.parts or rel(p).startswith(prefixes):
                continue
            if re.search(rf"\b{token}\b", p.read_text()):
                errors.append(f"{rel(p)}: names {token}, confined to {', '.join(prefixes)}")
    return errors


LOCK_ORDERS = [
    ["st.gate", "save_written", "st.persist", "sessions", "tokens", "alerts", "settings", "sx.config_keys", "model", "pane_tree"],
]
# Orders local to one file (the names are fields of a different struct there).
FILE_ORDERS = {"crates/seyal-core/src/runtime/families.rs": ["save_written", "store"]}
DOC_ORDERS = LOCK_ORDERS + [["more.save_written", "more.store"], ["agents", "ext.inner", "tokens"]]
GUARD = re.compile(r"^\s*let (?:mut )?\w+ = (?:self|rt|rt2|runtime)\.((?:st\.|sx\.)?[a-z_]+)\.(?:locked|lock)\(\);\s*$")
ANY_LOCK = re.compile(r"\b(?:self|rt|rt2|runtime)\.((?:st\.|sx\.)?[a-z_]+)\.(?:locked|lock)\(\)")


def lock_order_errors(files):
    """A guard of a later lock in a documented order held (bound with `let`) while an earlier one is taken."""
    errors = []
    for name, text in files:
        held = []
        for n, line in enumerate(text.split("#[cfg(test)]")[0].split("\n"), 1):
            ind = len(line) - len(line.lstrip())
            if line.strip():
                held = [(a, i) for a, i in held if i <= ind and not (line.strip().startswith("}") and i >= ind)]
            for m in ANY_LOCK.findall(line):
                for a, _ in held:
                    for order in ([FILE_ORDERS[name]] if name in FILE_ORDERS else LOCK_ORDERS):
                        if a in order and m in order and order.index(m) < order.index(a):
                            errors.append(f"{name}:{n}: takes {m} while holding {a}; docs/runtime.md lock order is {' > '.join(order)}")
            g = GUARD.match(line)
            if g:
                held.append((g.group(1), ind))
    return errors


def runtime_note_errors(root):
    doc = root / "docs/runtime.md"
    own = root / "crates/seyal-core/ownership.txt"
    if not doc.exists() or not own.exists():
        return []
    errors = []
    text = doc.read_text()
    domains = set()
    for line in own.read_text().splitlines():
        if line.startswith("layers "):
            domains = set(line.split()[1:])
    for d in sorted(domains):
        if not re.search(rf"^\| {re.escape(d)} \|", text, re.M):
            errors.append(f"docs/runtime.md: domain {d} has no row in the table")
    for order in DOC_ORDERS:
        if " > ".join(order) not in text.replace("`", ""):
            errors.append(f"docs/runtime.md: the lock order {' > '.join(order)} does not match scripts/check-boundaries.py LOCK_ORDERS/DOC_ORDERS")
    files = [(p.relative_to(root).as_posix(), p.read_text()) for p in sorted((root / "crates/seyal-core/src").rglob("*.rs"))]
    return errors + lock_order_errors(files)


def self_test():
    with tempfile.TemporaryDirectory() as d:
        root = pathlib.Path(d)
        for sub in ("crates/seyal-core/src", "crates/seyal-term/src", "crates/seyal-term/tests", "crates/seyal-protocol/src"):
            (root / sub).mkdir(parents=True)
        (root / "crates/seyal-core/Cargo.toml").write_text("[package]\nname = 'seyal-core'\n")
        (root / "crates/seyal-core/src/lib.rs").write_text("pub mod a;\n")
        good = (
            "use seyal_client::Client; use seyal_protocol::screen::Screen;\nuse seyal_core::{runtime::{ActionSpec, Runtime}};\n"
            "fn f() { seyal_core::server::serve_new(p); }\n"
        )
        (root / "crates/seyal-term/src/main.rs").write_text(good)
        assert [e for e in check(root) if "no longer uses" not in e] == [], check(root)
        (root / "crates/seyal-term/src/bad.rs").write_text("use seyal_core::{state_ext::persist};\n")
        (root / "crates/seyal-term/src/old.rs").write_text("use seyal_core::{client::Client, proto::ErrorBody, engine::api::Screen, screen_client::ImageFetch};\n")
        (root / "crates/seyal-core/src/leak.rs").write_text("use libghostty_vt::Terminal;\n")
        (root / "crates/seyal-term/tests/t.rs").write_text("fn f() { let _ = seyal_core::work::Store::load(None); }\n")
        errors = check(root)
        wanted = ["bad.rs: seyal-term uses seyal_core::state_ext", "leak.rs: names libghostty_vt",
                  "t.rs: seyal-term uses seyal_core::work"]
        for w in wanted:
            assert any(w in e for e in errors), (w, errors)
        for mod in ("client::Client", "proto::ErrorBody", "engine::api::Screen", "screen_client::ImageFetch"):
            assert any(f"old.rs: seyal-term uses seyal_core::{mod}," in e for e in errors), (mod, errors)
        assert len([e for e in errors if "no longer uses" not in e]) == 7, errors
        # Exact paths: an allowed module does not allow its other items (the mutation the old prefix rule missed).
        (root / "crates/seyal-term/src/deep.rs").write_text("use seyal_core::runtime::state::State;\n")
        (root / "crates/seyal-term/src/deep2.rs").write_text("fn f() { let _ = seyal_core::pool::Pool::new(); let _ = seyal_core::session::Other; }\n")
        errors = check(root)
        for w in ["deep.rs: seyal-term uses seyal_core::runtime::state::State", "deep2.rs: seyal-term uses seyal_core::pool::Pool::new", "deep2.rs: seyal-term uses seyal_core::session::Other"]:
            assert any(w in e for e in errors), (w, errors)
        (root / "crates/seyal-term/src/deep.rs").unlink()
        (root / "crates/seyal-term/src/deep2.rs").unlink()
        # Globs and unparsable groups are errors (and must not hang the reader).
        for i, text in enumerate(["use seyal_core::*;", "use seyal_core::{*};", "use seyal_core::{runtime::{*}};",
                                  "use seyal_core::runtime::*;", "use seyal_core::{", "use seyal_core::{runtime::Runtime, ?}"]):
            g = root / f"crates/seyal-term/src/glob{i}.rs"
            g.write_text(text + "\n")
            errors = check(root)
            assert any(f"glob{i}.rs: seyal-term uses seyal_core::" in e for e in errors), (text, errors)
            g.unlink()
        # An `as` rename is read as the renamed path (not as a path named `as`).
        (root / "crates/seyal-term/src/ren.rs").write_text("use seyal_core::{runtime::Runtime as R, session::Session as S};\n")
        assert not any("ren.rs" in e for e in check(root)), check(root)
        (root / "crates/seyal-term/src/ren.rs").write_text("use seyal_core::{runtime::Other as R};\n")
        assert any("ren.rs: seyal-term uses seyal_core::runtime::Other," in e for e in check(root)), check(root)
        (root / "crates/seyal-term/src/ren.rs").unlink()
        # A bare module in the allowlist itself is rejected.
        EMBEDDED.add("bare")
        try:
            assert any("EMBEDDED entry 'bare' names a whole module" in e for e in check(root)), check(root)
        finally:
            EMBEDDED.discard("bare")
        # A whole module is not an exact path: `use seyal_core::server;` fails.
        (root / "crates/seyal-term/src/whole.rs").write_text("use seyal_core::server;\n")
        assert any("whole.rs: seyal-term uses seyal_core::server," in e for e in check(root)), check(root)
        (root / "crates/seyal-term/src/whole.rs").unlink()
        (root / "crates/seyal-term/src/old.rs").unlink()
        (root / "crates/seyal-core/src/leak.rs").unlink()
        (root / "crates/seyal-term/src/bad.rs").unlink()
        (root / "crates/seyal-term/tests/t.rs").unlink()
        # The contract crate: prose may mention a scope, code may not name a transport or authority.
        (root / "crates/seyal-protocol/src/lib.rs").write_text("// scopes are the service's business\npub fn f() {}\n")
        (root / "crates/seyal-protocol/Cargo.toml").write_text("[package]\nname = 'seyal-protocol'\n")
        assert check(root) == [], check(root)
        (root / "crates/seyal-protocol/src/t.rs").write_text("use std::os::unix::net::UnixStream;\n")
        (root / "crates/seyal-protocol/src/a.rs").write_text("fn f(c: &Caller) {}\n")
        (root / "crates/seyal-protocol/src/c.rs").write_text("use seyal_core::proto;\n")
        errors = check(root)
        for w in ["t.rs: seyal-protocol names a transport", "a.rs: seyal-protocol names an authority", "c.rs: seyal-protocol names another Seyal crate"]:
            assert any(w in e for e in errors), (w, errors)
        (root / "crates/seyal-protocol/src/d.rs").write_text("fn f() { std::thread::spawn(|| ()); let _ = std::fs::read(p); }\n")
        (root / "crates/seyal-protocol/src/e.rs").write_text("use std::{io, process};\n")
        errors = check(root)
        for w in ["d.rs: seyal-protocol touches threads", "e.rs: seyal-protocol touches threads"]:
            assert any(w in e for e in errors), (w, errors)
        (root / "crates/seyal-protocol/Cargo.toml").write_text("[dependencies]\nseyal-core = { path = '../seyal-core' }\n")
        assert any("contract crate depends" in e for e in check(root))
        (root / "crates/seyal-client/src").mkdir(parents=True)
        (root / "crates/seyal-client/Cargo.toml").write_text("[dependencies]\nseyal-protocol = { path = '../seyal-protocol' }\n")
        (root / "crates/seyal-client/src/lib.rs").write_text("pub fn ok() {}\n")
        assert not any("seyal-client" in e for e in check(root)), check(root)
        (root / "crates/seyal-client/src/lib.rs").write_text("use seyal_core::runtime::Runtime;\n")
        (root / "crates/seyal-client/Cargo.toml").write_text("[dependencies]\nseyal-core = { path = '../seyal-core' }\n")
        errs = check(root)
        assert any("seyal-client names seyal-core" in e for e in errs) and any("client depends on a Seyal crate" in e for e in errs), errs
        (root / "crates/seyal-core/Cargo.toml").write_text("[dependencies]\nseyal-protocol = { path = '../seyal-protocol' }\nother = { path = '../x' }\n")
        assert any("sibling path other than seyal-protocol, seyal-client and seyal-browser" in e for e in check(root))
        (root / "crates/seyal-core/Cargo.toml").write_text('[dependencies]\nseyal-browser = { path = "../seyal-browser", optional = true }\n')
        assert not any("sibling path" in e for e in check(root)), check(root)
        (root / "crates/seyal-browser/src").mkdir(parents=True)
        (root / "crates/seyal-browser/Cargo.toml").write_text("[dependencies]\nseyal-core = { path = '../seyal-core' }\n")
        (root / "crates/seyal-browser/src/lib.rs").write_text("use seyal_core::runtime::Runtime;\n")
        errs = check(root)
        assert any("browser engine depends on a Seyal crate" in e for e in errs) and any("seyal-browser names another Seyal crate" in e for e in errs), errs
    rev = "fn f(){\n    let m = self.model.locked();\n    let s = self.sessions.locked();\n}\n"
    assert lock_order_errors([("a.rs", rev)]), "a reversed pair must be reported"
    rev2 = "fn f(){\n    let p = self.st.persist.locked();\n    let w = self.save_written.locked();\n}\n"
    assert lock_order_errors([("a.rs", rev2)]), "persist then save_written must be reported"
    rev3 = "fn f(){\n    let p = self.store.locked();\n    let w = self.save_written.locked();\n}\n"
    assert lock_order_errors([("crates/seyal-core/src/runtime/families.rs", rev3)]), "more: store then save_written must be reported"
    fwd = "fn f(){\n    let s = self.sessions.locked();\n    let m = self.model.locked();\n}\n"
    assert not lock_order_errors([("a.rs", fwd)])
    print("self-test ok: allowed paths pass; state_ext, work, a stray libghostty_vt, and transport/authority/Seyal crates in the contract crate are rejected")


if __name__ == "__main__":
    if "--self-test" in sys.argv:
        self_test()
        sys.exit(0)
    root = pathlib.Path(__file__).resolve().parent.parent
    errors = check(root)
    for e in errors:
        print(e, file=sys.stderr)
    if errors:
        sys.exit(1)
    print("dependency boundaries hold")
