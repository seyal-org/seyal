#!/usr/bin/env python3
"""The debt counts in docs/rust-standards.md are measured, never stale (ARCH-F19-13).

Measured on shipped code only: `crates/seyal-*/src` without test-only files (`tests.rs`, `*_tests.rs`),
comments and string literals blanked, and each `#[cfg(test)]` ITEM removed (not the rest of the
file). Definitions (the same words are in docs/rust-standards.md):
  result-string    named `fn`s (also trait methods) whose return type is `Result<_, String>` or
                   `Result<_, std::string::String>`, or `R<_>` where `R` is a local alias
                   `type R<T> = Result<T, String>` (the alias file and the files of its module
                   directory). Closures and `dyn Fn` types are not counted.
  unsafe-blocks    `unsafe { .. }` blocks in the same code (clippy requires SAFETY comments)
  unsafe-in-tests  `unsafe { .. }` blocks in `crates/seyal-*/tests` (whole files)
The doc carries `<!-- count:NAME=N -->` markers. The check fails when a marker differs from the
measurement: growth is a rule violation, a drop means the doc must be updated to the new number.
The same numbers live in `scripts/standards-baseline.txt` (`NAME=N` lines). The measurement must equal
the baseline file too, and a baseline value that is HIGHER than at the target base ref (`BASE_REF`,
default `origin/HEAD`, read with `git show`) needs a `growth-approved: <reason>`
line that the base file does not have: raising a count takes an explicit, visible line in the same
change, not just a doc edit. Outside a git checkout, when the base ref is unavailable, or before
the base contains a baseline file, the growth comparison is skipped with a note (the equality
checks still run). CI fetches full history and sets `BASE_REF` to the PR target branch or the
commit before a push.
Usage: check-standards-counts.py [root] | --self-test | --list (per-file counts, aliases not followed)
`#[cfg(all(test, ..))]` items are dropped like `#[cfg(test)]`; `#[cfg(any(test, ..))]` ones are kept (they ship).
"""
import os
import re
import sys
from pathlib import Path

UNSAFE = re.compile(r"\bunsafe\s*\{")
ALIAS = re.compile(r"\btype\s+(\w+)\s*(?:<\s*\w+\s*>)?\s*=\s*(?:std::result::)?Result\s*<\s*[\w:<>]+\s*,\s*(?:std::string::)?String\s*>")
ITEM_START = re.compile(r"(?:pub(?:\([^)]*\))?\s+)?(?:async\s+|unsafe\s+|const\s+|extern\s+(?:\"[^\"]*\"\s+)?)*(?:fn|mod|use|impl|struct|enum|trait|type|static|const|macro_rules)\b")


def raw_prefix_glued(text, i):
    """Whether the `r` at `i` continues an identifier (`bar"`), as opposed to starting `r"` or `br"`."""
    if i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_"):
        return False
    return not (text[i - 1] == "b" and (i < 2 or not (text[i - 2].isalnum() or text[i - 2] == "_")))


def blank(text):
    """The text with comments and the insides of string and char literals replaced by spaces."""
    out, i, n = [], 0, len(text)
    while i < n:
        c = text[i]
        if text.startswith("//", i):
            j = text.find("\n", i)
            j = n if j < 0 else j
            out.append(" " * (j - i))
            i = j
        elif text.startswith("/*", i):
            depth, j = 1, i + 2
            while j < n and depth:
                if text.startswith("/*", j):
                    depth, j = depth + 1, j + 2
                elif text.startswith("*/", j):
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
            out.append(re.sub(r"[^\n]", " ", text[i:j]))
            i = j
        elif c == "r" and re.match(r'r#*"', text[i:i + 8]) and not raw_prefix_glued(text, i):
            hashes = len(re.match(r"r(#*)", text[i:]).group(1))
            end = text.find('"' + "#" * hashes, i + 2 + hashes)
            end = n if end < 0 else end + 1 + hashes
            out.append(re.sub(r"[^\n]", " ", text[i:end]))
            i = end
        elif c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            out.append('"' + re.sub(r"[^\n]", " ", text[i + 1:j]) + '"')
            i = j + 1
        elif c == "'":
            m = re.match(r"'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]+\}|.)|[^\\'])'", text[i:])
            if m:
                out.append("'" + " " * (m.end() - 2) + "'")
                i += m.end()
            else:
                out.append(c)
                i += 1
        else:
            out.append(c)
            i += 1
    return "".join(out)


def drop_test_items(code):
    """`code` (already blanked) without each `#[cfg(test)]` item: a block, a `;` item or a field."""
    out, at = [], 0
    for m in re.finditer(r"#\[cfg\((?:test|all\(\s*test\b[^\]]*?)\)\]", code):
        if m.start() < at:
            continue
        out.append(code[at:m.start()])
        i = m.end()
        while True:  # further attributes of the same item
            w = re.compile(r"\s*#\[[^\]]*\]").match(code, i)
            if not w:
                break
            i = w.end()
        rest = code[i:].lstrip()
        item = bool(ITEM_START.match(rest))
        depth = {"(": 0, "[": 0, "{": 0}
        angle = 0
        j = i
        while j < len(code):
            ch = code[j]
            if ch in "([{":
                depth[ch] += 1
            elif ch in ")]}":
                key = {")": "(", "]": "[", "}": "{"}[ch]
                depth[key] -= 1
                if depth[key] < 0:  # the closer of the enclosing struct, tuple or parameter list
                    j -= 1
                    break
                if item and ch == "}" and not any(depth.values()):
                    break
            elif not item and ch == "<":
                angle += 1
            elif not item and ch == ">" and code[j - 1] != "-" and angle > 0:
                angle -= 1
            elif ch == ";" and not any(depth.values()):
                break
            elif ch == "," and not item and not any(depth.values()) and angle == 0:
                break
            j += 1
        at = j + 1
    out.append(code[at:])
    return "".join(out)


def returns_string_error(ret, aliases):
    """Whether the return type text (up to `{`, `;` or `where`) is `Result<_, String>` or a String alias."""
    ret = ret.strip()
    if ret in aliases:  # a non-generic alias: `type X = Result<u8, String>`
        return True
    m = re.match(r"((?:(?:std|core)::result::)?\w+)\s*<", ret)
    if not m:
        return False
    if m.group(1) in aliases:
        return True
    if m.group(1) not in ("Result", "std::result::Result", "core::result::Result"):
        return False
    depth, args, cur = 0, [], []
    for ch in ret[m.end():]:
        if ch in "<([":
            depth += 1
        elif ch in ">)]":
            if depth == 0:
                break
            depth -= 1
        if ch == "," and depth == 0:
            args.append("".join(cur))
            cur = []
        else:
            cur.append(ch)
    args.append("".join(cur))
    if not args[-1].strip():  # rustfmt's trailing comma
        args.pop()
    return len(args) == 2 and args[1].strip() in ("String", "std::string::String")


def string_result_fns(code, aliases):
    n = 0
    for m in re.finditer(r"\bfn\s+(?:r#)?\w+", code):
        i = m.end()
        if i < len(code) and code[i] == "<":  # generics
            depth = 0
            while i < len(code):
                depth += code[i] == "<"
                depth -= code[i] == ">" and code[i - 1] != "-"
                i += 1
                if depth == 0:
                    break
        while i < len(code) and code[i].isspace():
            i += 1
        if i >= len(code) or code[i] != "(":
            continue
        depth = 0
        while i < len(code):
            depth += code[i] == "("
            depth -= code[i] == ")"
            i += 1
            if depth == 0:
                break
        w = re.compile(r"\s*->\s*").match(code, i)
        if not w:
            continue
        j, depth = w.end(), 0
        while j < len(code):
            ch = code[j]
            if ch in "<([":
                depth += 1
            elif ch in ">)]" and not (ch == ">" and code[j - 1] == "-"):
                depth -= 1
            elif depth <= 0 and (ch in "{;" or code.startswith("where", j)):
                break
            j += 1
        n += returns_string_error(code[w.end():j], aliases)
    return n


def shipped_files(root):
    for p in sorted(Path(root).glob("crates/seyal-*/src/**/*.rs")):
        if p.name == "tests.rs" or p.name.endswith("_tests.rs") or "target" in p.parts:
            continue
        yield p


def measure(root):
    root = Path(root)
    code = {p: drop_test_items(blank(p.read_text())) for p in shipped_files(root)}
    alias_scope = {}  # alias name -> files it applies to
    for p, text in code.items():
        for m in ALIAS.finditer(text):
            scope = {p}
            if p.name != "mod.rs" and p.parent / p.stem in [q.parent for q in code]:
                scope |= {q for q in code if p.parent / p.stem in q.parents}
            alias_scope.setdefault(m.group(1), set()).update(scope)
    totals = {"result-string": 0, "unsafe-blocks": 0}
    for p, text in code.items():
        aliases = {a for a, files in alias_scope.items() if p in files}
        totals["result-string"] += string_result_fns(text, aliases)
        totals["unsafe-blocks"] += len(UNSAFE.findall(text))
    totals["unsafe-in-tests"] = sum(
        len(UNSAFE.findall(blank(p.read_text()))) for p in root.glob("crates/seyal-*/tests/**/*.rs")
    )
    return totals


def text_problems(root):
    """No home-directory path in the docs (`/Users/Shared/` is a system path and allowed); no name from
    the private denylist in source. The denylist is data kept outside the repository: a file named by
    `SEYAL_NAME_DENYLIST`, one case-insensitive term per line (blank lines and `#` comments ignored).
    Without it the name check is skipped; review catches the rest."""
    errs = []
    for p in sorted(Path(root).glob("docs/**/*.md")):
        for n, line in enumerate(p.read_text().splitlines(), 1):
            if re.search(r"/Users/(?!Shared/)[A-Za-z0-9._-]+/|/home/[a-z][A-Za-z0-9._-]*/", line):
                errs.append(f"{p.relative_to(root)}:{n}: a home-directory path; use a placeholder such as <repository>")
    terms = denylist()
    if terms:
        pattern = re.compile("|".join(re.escape(x) for x in terms), re.I)
        for p in sorted(Path(root).glob("crates/seyal-*/**/*.rs")):
            if "target" in p.parts:
                continue
            for n, line in enumerate(p.read_text().splitlines(), 1):
                if pattern.search(line):
                    errs.append(f"{p.relative_to(root)}:{n}: names a product on the private denylist")
    return errs


def denylist():
    """Terms from the file named by `SEYAL_NAME_DENYLIST`; empty when it is unset or unreadable."""
    path = os.environ.get("SEYAL_NAME_DENYLIST")
    if not path:
        return []
    try:
        lines = Path(path).read_text().splitlines()
    except OSError:
        return []
    return [x.strip() for x in lines if x.strip() and not x.lstrip().startswith("#")]


def listing(root):
    """Per-file counts of the shipped code, for `--list`."""
    root = Path(root)
    rows = []
    for p in shipped_files(root):
        text = drop_test_items(blank(p.read_text()))
        r, u = string_result_fns(text, set()), len(UNSAFE.findall(text))
        if r or u:
            rows.append(f"{p.relative_to(root)}: result-string(no aliases) {r}, unsafe {u}")
    return rows


BASELINE = "scripts/standards-baseline.txt"
BASE_REF = "origin/HEAD"
NOTED = []


def read_baseline(text):
    values, approvals = {}, set()
    for line in text.splitlines():
        line = line.strip()
        if line.startswith("growth-approved:"):
            if line[len("growth-approved:"):].strip():
                approvals.add(line)
        elif "=" in line and not line.startswith("#"):
            k, v = line.split("=", 1)
            if v.strip().isdigit():
                values[k.strip()] = int(v.strip())
    return values, approvals


def base_baseline(root):
    """The baseline text at the configured target base ref, or None when unavailable."""
    import subprocess

    ref = os.environ.get("BASE_REF", BASE_REF)
    try:
        r = subprocess.run(["git", "-C", str(root), "show", f"{ref}:{BASELINE}"], capture_output=True, timeout=30)
    except (OSError, subprocess.SubprocessError):
        return None
    return r.stdout.decode() if r.returncode == 0 else None


def baseline_problems(root, got, base_text="__read__"):
    path = Path(root) / BASELINE
    if not path.exists():
        return [f"{BASELINE} is missing"]
    values, approvals = read_baseline(path.read_text())
    errs = []
    for name, n in got.items():
        if values.get(name) != n:
            errs.append(f"{BASELINE}: {name} is {values.get(name)}, measured {n}; the baseline must equal the source")
    if base_text == "__read__":
        base_text = base_baseline(root)
    if base_text is None:
        if not NOTED:
            NOTED.append(1)
            print(f"standards counts: no baseline at target ref ({os.environ.get('BASE_REF', BASE_REF)}) to compare with; growth not checked", file=sys.stderr)
        return errs
    old, old_approvals = read_baseline(base_text)
    grown = sorted(k for k, v in values.items() if v > old.get(k, v))
    if grown and not (approvals - old_approvals):
        ref = os.environ.get("BASE_REF", BASE_REF)
        errs.append(f"{BASELINE}: {', '.join(grown)} increased against {ref}; add a new `growth-approved: <reason>` line in this change, or remove the growth")
    return errs


def problems(root):
    doc = (Path(root) / "docs/rust-standards.md").read_text()
    got = measure(root)
    errs = baseline_problems(root, got)
    for name, n in got.items():
        m = re.search(rf"<!-- count:{name}=(\d+) -->", doc)
        if not m:
            errs.append(f"docs/rust-standards.md: marker `<!-- count:{name}=N -->` is missing (measured {n})")
        elif int(m.group(1)) != n:
            word = "grew" if n > int(m.group(1)) else "shrank"
            errs.append(f"{name} {word}: documented {m.group(1)}, measured {n} (no growth is allowed; if it shrank, update the doc)")
    return errs + text_problems(root)


def self_test():
    import tempfile

    def counts(src, extra=None):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            (root / "crates/seyal-core/src").mkdir(parents=True)
            (root / "crates/seyal-core/src/a.rs").write_text(src)
            for name, text in (extra or {}).items():
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                (root / name).write_text(text)
            return measure(root)

    base = "fn f() -> Result<u8, String> { unsafe { g() } }\n"
    assert counts(base)["result-string"] == 1 and counts(base)["unsafe-blocks"] == 1
    # Only the test ITEM is dropped: code after a cfg(test) field, `mod tests;`, use or block counts.
    tail = "fn late() -> Result<(), String> { unsafe { h() } }\n"
    for head in (
        "struct S {\n    #[cfg(test)]\n    probe: std::sync::Arc<Vec<u8>>,\n    x: u8,\n}\n",
        "#[cfg(test)]\nmod tests;\n",
        "#[cfg(test)]\nuse std::fmt;\n",
        "#[cfg(test)]\nmod t { fn f() -> Result<(), String> { unsafe { z() } } }\n",
        "#[cfg(test)]\nfn t(x: [u8; 4]) -> Result<(), String> { unsafe { z() } }\n",
    ):
        c = counts(base + head + tail)
        assert (c["result-string"], c["unsafe-blocks"]) == (2, 2), (head, c)
    # Hiding places the first version missed: attributes inside a tuple struct or a parameter list,
    # byte raw strings, rustfmt's multi-line return type, other paths of Result, plain aliases,
    # raw identifiers and `cfg(all(test, ..))` items.
    tail2 = "fn late() -> Result<(), String> { unsafe { h() } }\n"
    for head in (
        "struct S(#[cfg(test)] u8, u8);\n",
        "fn p(#[cfg(test)] a: u8) -> u8 { 0 }\n",
        "fn q(a: u8, #[cfg(test)] b: u8) -> u8 { a }\n",
        'const B: &[u8] = br#"a"b"#;\n',
        "#[cfg(all(test, feature = \"x\"))]\nmod t { fn f() -> Result<(), String> { unsafe { z() } } }\n",
    ):
        c = counts(head + tail2)
        assert (c["result-string"], c["unsafe-blocks"]) == (1, 1), (head, c)
    c = counts(
        "fn a() -> Result<\n    std::collections::HashMap<String, Vec<u8>>,\n    String,\n> { todo!() }\n"
        "fn b() -> std::result::Result<u8, String> { Ok(1) }\n"
        "type X = Result<u8, String>;\nfn c() -> X { Ok(1) }\n"
        "fn r#type() -> Result<u8, String> { Ok(1) }\n"
    )
    assert c["result-string"] == 4, c
    # Closures, dyn Fn types, comments and strings are not functions.
    noise = 'fn k(f: &dyn Fn() -> Result<(), String>) { let _ = |x| -> Result<u8, String> { Ok(1) }; }\n// fn c() -> Result<u8, String> { unsafe { x } }\nconst S: &str = "unsafe { y } fn z() -> Result<u8, String>";\n'
    assert counts(noise)["result-string"] == 0 and counts(noise)["unsafe-blocks"] == 0, counts(noise)
    # Forms of the String error and a module-local alias.
    c = counts(
        "type R<T> = Result<T, String>;\nfn a() -> R<u8> { Ok(1) }\nfn b() -> Result<u8, std::string::String> { Ok(1) }\n"
        "fn c<T>(x: T) -> Result<Vec<u8>, String>\nwhere T: Copy { Ok(vec![]) }\nfn d() -> Result<u8, Box<str>> { Ok(1) }\n"
        "fn e() -> Result<std::collections::HashMap<String, String>, std::io::Error> { todo!() }\n",
        {"crates/seyal-core/src/a/sub.rs": "fn s() -> R<u8> { Ok(1) }\n", "crates/seyal-core/src/other.rs": "fn o() -> R<u8> { Ok(1) }\n",
         "crates/seyal-core/src/a/tests.rs": "fn t() -> Result<u8, String> { Ok(1) }\n"},
    )
    assert c["result-string"] == 4, c  # a, b, c and sub.rs; not d, e, other.rs (a different R) or tests.rs
    with tempfile.TemporaryDirectory() as d:
        root = Path(d)
        (root / "crates/seyal-core/src").mkdir(parents=True)
        (root / "crates/seyal-core/src/a.rs").write_text(base)
        (root / "docs").mkdir()
        doc = "<!-- count:result-string=1 --> <!-- count:unsafe-blocks=1 --> <!-- count:unsafe-in-tests=0 -->"
        (root / "docs/rust-standards.md").write_text(doc)
        (root / "scripts").mkdir()
        (root / BASELINE).write_text("result-string=1\nunsafe-blocks=1\nunsafe-in-tests=0\n")
        assert problems(root) == [], problems(root)
        # Growth against the target base ref: refused without a new approval line, accepted with one.
        base = "result-string=1\nunsafe-blocks=0\nunsafe-in-tests=0\n"
        assert any("increased" in e for e in baseline_problems(root, measure(root), base))
        (root / BASELINE).write_text("result-string=1\nunsafe-blocks=1\nunsafe-in-tests=0\ngrowth-approved: one block for the platform probe\n")
        assert baseline_problems(root, measure(root), base) == []
        # An approval the base already had does not count again.
        assert any("increased" in e for e in baseline_problems(root, measure(root), base + "growth-approved: one block for the platform probe\n"))
        # No growth, no approval needed; a baseline that disagrees with the source is a problem.
        assert baseline_problems(root, measure(root), "result-string=1\nunsafe-blocks=1\nunsafe-in-tests=0\n") == []
        (root / BASELINE).write_text("result-string=1\nunsafe-blocks=3\nunsafe-in-tests=0\n")
        assert any("must equal the source" in e for e in baseline_problems(root, measure(root), None))
        (root / BASELINE).write_text("result-string=1\nunsafe-blocks=1\nunsafe-in-tests=0\n")
        (root / "crates/seyal-core/src/b.rs").write_text("fn g() -> Result<(), String> { Ok(()) }\n")
        assert any("result-string grew" in e for e in problems(root))
        (root / "crates/seyal-core/src/b.rs").write_text("fn g() { unsafe { h() } }\n")
        assert any("unsafe-blocks grew" in e for e in problems(root))
        (root / "crates/seyal-core/src/b.rs").unlink()
        (root / "docs/rust-standards.md").write_text("<!-- count:result-string=2 --> <!-- count:unsafe-blocks=1 --> <!-- count:unsafe-in-tests=0 -->")
        assert any("result-string shrank" in e for e in problems(root))
        (root / "docs/x.md").write_text("cd /Users/someone/proj\n")
        (root / "docs/y.md").write_text("see /Users/Shared/x\n")
        (root / "crates/seyal-core/src/c.rs").write_text("// like Example Product\n")
        deny = root / "denylist.txt"
        deny.write_text("# private terms\nexample product\n")
        os.environ["SEYAL_NAME_DENYLIST"] = str(deny)
        assert len(text_problems(root)) == 2, text_problems(root)
        (root / "docs/x.md").write_text("cd <repository>/proj\n")
        (root / "crates/seyal-core/src/c.rs").write_text("// like others\n")
        assert text_problems(root) == []
        del os.environ["SEYAL_NAME_DENYLIST"]
        (root / "docs/rust-standards.md").write_text("no markers")
        assert len(problems(root)) == 3
    print("self-test ok: growth, shrinkage, a missing marker, code after cfg(test) items and noise are handled")


if __name__ == "__main__":
    if sys.argv[1:] == ["--list"]:
        print("\n".join(listing(Path(__file__).resolve().parent.parent)))
        sys.exit(0)
    if sys.argv[1:] == ["--self-test"]:
        self_test()
        sys.exit(0)
    root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent.parent
    errs = problems(root)
    for e in errs:
        print(e, file=sys.stderr)
    if not errs:
        print("standards counts: documented numbers match the source")
    sys.exit(1 if errs else 0)
