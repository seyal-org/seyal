#!/usr/bin/env python3
"""Every place Seyal can reach a network or start an external program is listed (roadmap E2).

Scans shipped code (`crates/seyal-{core,client,protocol,browser,term}/src`, without test-only
files and without each item that follows a column-0 `#[cfg(test)]`) for:
  socket:T::f      a `TcpListener|TcpStream|UdpSocket|UnixListener|UnixStream` bind or connect
  http:NAME        a use of an HTTP client crate (`ureq`, `reqwest`, `hyper`, ..)
  spawn:ARG        a process start: `Command::new(ARG)` (or an alias `C::new`), `childenv::command(ARG)`,
                   `CommandBuilder::new(ARG)`, `gitsafe::command(.., Profile::P)` (as `git-P`)
  program:NAME     a string literal naming a program that reaches out or opens things
                   (curl, docker, osascript, xdg-open, open, ..)
  git-net:SUB      a git subcommand that talks to a remote, as a string literal
  url:SCHEME://HOST an http(s) URL in a string
Each finding must be covered by a `[[entry]]` (a request or program, with its purpose, trigger,
default, data and switch) or a `[[not_a_request]]` (with its reason) in
`docs/network-inventory.toml`. An entry that no longer matches anything fails too, and
`docs/network-and-data.md` must equal the page generated from the inventory.

Usage: check-network-inventory.py [root] | --write [root] (regenerate the page) | --self-test
"""
import re
import sys
import tomllib
from pathlib import Path

CRATES = ["seyal-core", "seyal-client", "seyal-protocol", "seyal-browser", "seyal-term"]
INVENTORY = "docs/network-inventory.toml"
PAGE = "docs/network-and-data.md"
TRIGGERS = ["user action", "opt-in setting", "automatic"]
DEFAULTS = ["off", "on"]
KINDS = ["network request", "program", "local socket"]
REQUIRED = ["id", "kind", "where", "finds", "purpose", "trigger", "default", "data_sent",
            "data_kept", "turn_off", "pack"]

SOCKET = re.compile(r"\b(TcpListener|TcpStream|UdpSocket|UnixListener|UnixStream)::(bind|connect\w*)\b")
HTTP = re.compile(r"\b(ureq|reqwest|hyper|isahc|attohttpc|surf|curl)::")
SPAWN = re.compile(r"\b(?:Command::new|\bC::new|childenv::command|CommandBuilder::new|gitsafe::command|gitsafe::read_command_until)\s*\(")
GITNET = re.compile(r'"(ls-remote|fetch|pull|push|clone)"')
PROG = re.compile(r'"(?:/[a-z/]+/)?(curl|wget|scp|sftp|docker|podman|kubectl|osascript|xdg-open|caffeinate|rsync|rundll32)"|Ok\("(open)"\)')
URL = re.compile(r"\b(https?)://(\[[0-9a-fA-F:]+\]|[A-Za-z0-9][A-Za-z0-9.-]*)")


def test_only(rel):
    p = rel.split("/")
    return "tests" in p[:-1] or p[-1] == "tests.rs" or p[-1].endswith("_tests.rs")


def balanced(text, i):
    """The text from `i` (just after a `(`) to its matching `)`."""
    depth, j = 1, i
    while j < len(text) and depth:
        depth += {"(": 1, ")": -1}.get(text[j], 0)
        j += 1
    return text[i:j - 1]


def norm(arg):
    return re.sub(r"\s+", " ", arg).strip().lstrip("&")


def drop_test_items(text):
    """Removes each item that follows a column-0 `#[cfg(test)]`. The code is rustfmt-formatted, so
    an item starting in column 0 ends at its `;` line or at the next line that is just `}`."""
    lines, out, i = text.split("\n"), [], 0
    while i < len(lines):
        if lines[i] != "#[cfg(test)]":
            out.append(lines[i])
            i += 1
            continue
        i += 1
        while i < len(lines) and lines[i].startswith("#["):
            i += 1
        if i < len(lines) and lines[i].rstrip().endswith(";"):
            i += 1
            continue
        while i < len(lines) and lines[i].rstrip() != "}":
            i += 1
        i += 1
    return "\n".join(out)


def scan_text(text):
    """The set of findings in one file's source."""
    text = drop_test_items(text)
    text = "\n".join(l for l in text.split("\n") if not l.lstrip().startswith("//"))
    out = set()
    for m in SOCKET.finditer(text):
        out.add(f"socket:{m[1]}::{m[2]}")
    for m in HTTP.finditer(text):
        out.add(f"http:{m[1]}")
    for m in SPAWN.finditer(text):
        arg = balanced(text, m.end())
        if m[0].startswith("gitsafe::read_command_until"):
            out.add("spawn:git-Read")
        elif m[0].startswith("gitsafe::command"):
            out.add("spawn:git-" + ("Publish" if "Publish" in arg else "Read"))
        else:
            out.add("spawn:" + norm(arg))
    for m in PROG.finditer(text):
        out.add(f"program:{m[1] or m[2]}")
    for m in GITNET.finditer(text):
        out.add(f"git-net:{m[1]}")
    for m in URL.finditer(text):
        out.add(f"url:{m[1]}://{m[2]}")
    return out


def scan(root):
    found = {}
    for c in CRATES:
        for f in sorted((root / "crates" / c).glob("src/**/*.rs")):
            rel = f.relative_to(root).as_posix()
            if test_only(rel):
                continue
            toks = scan_text(f.read_text())
            if toks:
                found[rel] = toks
    return found


def covers(where, rel):
    return any(rel == w or (w.endswith("/") and rel.startswith(w)) for w in where)


def pack_ids(root):
    text = (root / "crates/seyal-core/src/packs/mod.rs").read_text()
    body = text.split("pub static PACKS")[1]
    return ["core"] + re.findall(r'^\s*id:\s*"([a-z]+)"', body, re.M)


def check(root, found, inv, packs):
    errs = []
    ids = set()
    for e in inv.get("entry", []):
        miss = [k for k in REQUIRED if k not in e]
        if miss:
            errs.append(f"entry {e.get('id', '?')}: missing {miss}")
            continue
        if e["id"] in ids:
            errs.append(f"duplicate id {e['id']}")
        ids.add(e["id"])
        for k, allowed in (("trigger", TRIGGERS), ("default", DEFAULTS), ("kind", KINDS), ("pack", packs)):
            if e[k] not in allowed:
                errs.append(f"entry {e['id']}: {k} {e[k]!r} not one of {allowed}")
        if e["kind"] == "network request" and "hosts" not in e:
            errs.append(f"entry {e['id']}: a network request names its `hosts` ([] when the person chooses)")
    for e in inv.get("not_a_request", []):
        if any(k not in e for k in ("where", "finds", "reason")):
            errs.append(f"not_a_request {e.get('finds')}: needs where, finds and reason")
    groups = [g for g in inv.get("entry", []) + inv.get("not_a_request", []) if "where" in g and "finds" in g]
    for rel, toks in found.items():
        for t in sorted(toks):
            if not any(covers(g["where"], rel) and t in g["finds"] for g in groups):
                errs.append(f"NEW, not in {INVENTORY}: {rel}  {t}")
    for g in groups:
        name = g.get("id", "not_a_request")
        for w in g["where"]:
            if not (root / w).exists():
                errs.append(f"{name}: {w} does not exist")
        for t in g["finds"]:
            if not any(covers(g["where"], rel) and t in toks for rel, toks in found.items()):
                errs.append(f"STALE {name}: {t} no longer found in {g['where']}")
    return errs


def cell(s):
    return str(s).replace("|", "\\|").replace("\n", " ")


def table(es):
    L = ["| What | Purpose | Starts when | Default | Sends | Keeps | Turn off | Pack |",
         "|---|---|---|---|---|---|---|---|"]
    for e in es:
        L.append("| " + " | ".join(cell(e[k]) for k in (
            "id", "purpose", "trigger", "default", "data_sent", "data_kept", "turn_off", "pack")) + " |")
    return L


def render(inv):
    es = inv["entry"]
    nets = [e for e in es if e["kind"] == "network request"]
    progs = [e for e in es if e["kind"] == "program"]
    loc = [e for e in es if e["kind"] == "local socket"]
    L = ["<!-- Generated by scripts/check-network-inventory.py from docs/network-inventory.toml. Do not edit. -->",
         "# What Seyal sends, runs and stores", "",
         "This page lists every network request Seyal makes itself and every outside program it can start. "
         "It is generated from a reviewed inventory, and a check fails when the code gains a request or "
         "program that is not listed.", "",
         "- **No telemetry.** No usage analytics, no crash reporting, no account.",
         "- **No network listener.** The service listens on a local Unix socket, owner-only. It opens no TCP or UDP port.",
         "- **Pane programs are not covered.** Whatever you or an agent run inside a terminal pane (shells, "
         "agent tools, package managers) uses the network as that program wishes. Seyal neither sees nor limits it.",
         "- **Default** says whether the row is active without you doing anything. `off` means nothing happens until you ask.",
         "- **Tested level:** a source scan (stand-in) checks every row on each change. "
         "A live packet capture of an idle install has not been run yet.", "",
         "## Requests Seyal makes itself", ""] + table(nets)
    L += ["", "## Programs Seyal can start", "",
          "Seyal starts these with your privileges. Whether one uses the network is up to the program. "
          "Seyal's own socket and token variables are removed from the environment first.", ""] + table(progs)
    L += ["", "## Local sockets", ""] + table(loc)
    hosts = sorted({h for e in nets for h in e["hosts"]})
    L += ["", "## Names to allow on a filtered network", ""]
    L += [f"- `{h}`" for h in hosts] or ["- none"]
    L += ["", "Hosts reached by ssh, git, the browser and the programs above are the ones you choose; "
          "Seyal fixes none of them.", ""]
    return "\n".join(L)


def run(root, write):
    inv = tomllib.loads((root / INVENTORY).read_text())
    errs = check(root, scan(root), inv, pack_ids(root))
    page = render(inv)
    p = root / PAGE
    if write:
        p.write_text(page)
    elif not p.exists() or p.read_text() != page:
        errs.append(f"{PAGE} differs from the inventory: run scripts/check-network-inventory.py --write")
    return errs


def self_test():
    assert scan_text('// Command::new("x")\nlet c = Command::new("curl");\nlet u = "https://a.example/x";') == {
        'spawn:"curl"', "program:curl", "url:https://a.example"}
    assert scan_text('fn f(){ UnixListener::bind(p) }\n#[cfg(test)]\nmod t {\n    fn x() { TcpStream::connect(1) }\n}\nfn g(){ Command::new("a") }') == {
        "socket:UnixListener::bind", 'spawn:"a"'}
    assert scan_text('childenv::command(ssh::program()).x(); gitsafe::command(d, Profile::Publish); "fetch"') == {
        "spawn:ssh::program()", "spawn:git-Publish", "git-net:fetch"}
    assert scan_text('gitsafe::read_command_until(dir, deadline_with_Publish);') == {"spawn:git-Read"}
    assert scan_text('// https://a.b\n"https://"') == set()
    assert test_only("crates/x/src/a/tests.rs") and test_only("crates/x/src/b_tests.rs")
    assert not test_only("crates/x/src/b.rs")
    errs = check(Path("."), {"crates/seyal-core/src/a.rs": {"url:https://x.y"}}, {}, [])
    assert errs and errs[0].startswith("NEW"), errs
    stale = check(Path("."), {}, {"not_a_request": [{"where": ["a.rs"], "finds": ["url:http://z"], "reason": "r"}]}, [])
    assert any(e.startswith("STALE") for e in stale), stale
    print("self-test ok")


if __name__ == "__main__":
    args = sys.argv[1:]
    if "--self-test" in args:
        self_test()
        sys.exit(0)
    rest = [a for a in args if not a.startswith("--")]
    base = Path(rest[0]) if rest else Path(__file__).resolve().parent.parent
    problems = run(base, "--write" in args)
    for p in problems:
        print(p)
    sys.exit(1 if problems else 0)
