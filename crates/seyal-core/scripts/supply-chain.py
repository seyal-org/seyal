#!/usr/bin/env python3
"""SBOM, third-party notices and build provenance for seyal-core, from the exact dependency
graph cargo resolved (Cargo.lock). Offline. Usage:
  supply-chain.py --out DIR [--bin PATH]... [--check]
Writes DIR/SBOM.cdx.json (CycloneDX 1.5), DIR/THIRD_PARTY_NOTICES.txt, DIR/PROVENANCE.json.
--check exits 1 when a component has no declared license or only a copyleft one (needs review).
Code fetched at build time (the native terminal core) and the pinned build toolchain are listed too.
The graph is the one for the platform being packaged (CARGO_BUILD_TARGET, else the host).
The SBOM and notices are deterministic: the same lock file and platform give the same bytes."""
import argparse, hashlib, json, os, pathlib, platform, subprocess, sys

HERE = pathlib.Path(__file__).resolve().parent.parent
BAD = ("GPL", "AGPL", "LGPL", "SSPL", "BUSL", "CC-BY-NC")


def run(*a, cwd=HERE):
    try:
        return subprocess.check_output(a, cwd=cwd, stderr=subprocess.DEVNULL, text=True).strip()
    except Exception:
        return None


def sha256(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 16), b""):
            h.update(chunk)
    return h.hexdigest()


def target():
    """The platform the packaged binaries are built for: CARGO_BUILD_TARGET, else rustc's host."""
    t = os.environ.get("CARGO_BUILD_TARGET")
    if t:
        return t
    for line in (run("rustc", "-vV") or "").splitlines():
        if line.startswith("host: "):
            return line[len("host: "):].strip()
    return None


def closure():
    # Only the dependencies of the platform being packaged: what its binaries contain, and what a
    # build for it has already put in the registry cache (another platform's crates are not there,
    # so the whole graph would need the network).
    base = ["cargo", "metadata", "--format-version", "1", "--locked"]
    t = target()
    if t:
        base += ["--filter-platform", t]
    try:
        # Offline first: the sources of a built tree are already in the registry cache.
        out = subprocess.check_output(base + ["--offline"], cwd=HERE, stderr=subprocess.PIPE)
    except subprocess.CalledProcessError:
        try:
            out = subprocess.check_output(base, cwd=HERE, stderr=subprocess.PIPE)
        except subprocess.CalledProcessError as e:
            sys.exit("cargo metadata failed:\n" + e.stderr.decode(errors="replace"))
    m = json.loads(out)
    pk = {p["id"]: p for p in m["packages"]}
    nodes = {n["id"]: n for n in m["resolve"]["nodes"]}
    root = next(p["id"] for p in m["packages"] if p["name"] == "seyal-core" and p["manifest_path"].startswith(str(HERE)))
    seen, stack, kinds = {}, [root], {}
    while stack:
        i = stack.pop()
        if i in seen:
            continue
        seen[i] = pk[i]
        for d in nodes[i]["deps"]:
            # Development-only dependencies are not shipped.
            ks = {k["kind"] for k in d["dep_kinds"]}
            if ks == {"dev"}:
                continue
            kinds.setdefault(d["pkg"], set()).update(k or "normal" for k in ks)
            stack.append(d["pkg"])
    return root, seen, kinds


def lock_checksums():
    out, cur = {}, {}
    for line in (HERE / "Cargo.lock").read_text().splitlines():
        if line.startswith("[[package]]"):
            if cur.get("name"):
                out[(cur["name"], cur.get("version"))] = cur.get("checksum")
            cur = {}
        elif " = " in line:
            k, v = line.split(" = ", 1)
            cur[k] = v.strip('"')
    if cur.get("name"):
        out[(cur["name"], cur.get("version"))] = cur.get("checksum")
    return out


def needs_review(lic):
    if not lic:
        return True
    alts = [a.strip() for a in lic.replace("(", "").replace(")", "").replace("/", " OR ").split(" OR ")]
    return all(any(b in a for b in BAD) for a in alts)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--bin", action="append", default=[])
    ap.add_argument("--check", action="store_true")
    a = ap.parse_args()
    out = pathlib.Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    root, pkgs, kinds = closure()
    sums = lock_checksums()
    comps, review, notices = [], [], {}
    for i, p in sorted(pkgs.items(), key=lambda kv: (kv[1]["name"], kv[1]["version"])):
        if i == root:
            continue
        lic = p.get("license")
        if needs_review(lic):
            review.append({"name": p["name"], "version": p["version"], "license": lic or "UNDECLARED"})
        src = p.get("source") or ""
        c = {"type": "library", "bom-ref": f"pkg:cargo/{p['name']}@{p['version']}", "name": p["name"], "version": p["version"],
             "purl": f"pkg:cargo/{p['name']}@{p['version']}",
             "scope": "required" if "normal" in kinds.get(i, {"normal"}) else "optional",
             "licenses": [{"expression": lic}] if lic else [],
             "properties": [{"name": "source", "value": src or "path"}]}
        cs = sums.get((p["name"], p["version"]))
        if cs:
            c["hashes"] = [{"alg": "SHA-256", "content": cs}]
        if p.get("repository"):
            c["externalReferences"] = [{"type": "vcs", "url": p["repository"]}]
        comps.append(c)
        d = pathlib.Path(p["manifest_path"]).parent
        for f in sorted(d.glob("*")):
            n = f.name.upper()
            if f.is_file() and n.startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")) and f.stat().st_size < 200_000:
                text = f.read_text(errors="replace")
                notices.setdefault(hashlib.sha256(text.encode()).hexdigest(), [text, []])[1].append(f"{p['name']} {p['version']}")
    # Code that is fetched or downloaded at build time sits outside Cargo.lock: list it too.
    import re
    for i, p in pkgs.items():
        if p["name"].endswith("-sys"):
            bs = pathlib.Path(p["manifest_path"]).parent / "build.rs"
            if bs.exists():
                t = bs.read_text(errors="replace")
                repo = re.search(r'const\s+\w*REPO\w*\s*:\s*&str\s*=\s*"([^"]+)"', t)
                commit = re.search(r'const\s+\w*COMMIT\w*\s*:\s*&str\s*=\s*"([0-9a-f]{40})"', t)
                if repo and commit:
                    comps.append({"type": "library", "bom-ref": f"git:{repo.group(1)}@{commit.group(1)}", "name": repo.group(1).rstrip("/").split("/")[-1].removesuffix(".git"),
                                  "version": commit.group(1), "licenses": [],
                                  "properties": [{"name": "source", "value": f"{repo.group(1)} (fetched by {p['name']} build.rs at build time)"},
                                                 {"name": "license-note", "value": "not declared in Cargo metadata: confirm from the upstream repository at this commit"}],
                                  "externalReferences": [{"type": "vcs", "url": repo.group(1)}]})
                    review.append({"name": comps[-1]["name"], "version": commit.group(1)[:12], "license": "UNDECLARED (fetched at build time)"})
    ws = (HERE / "scripts" / "with-zig.sh").read_text()
    zv = re.search(r"^VERSION=(\S+)", ws, re.M)
    if zv:
        sums = dict(re.findall(r"(\w+-\w+)\) sum=([0-9a-f]{64})", ws))
        comps.append({"type": "application", "bom-ref": f"zig@{zv.group(1)}", "name": "zig", "version": zv.group(1), "scope": "excluded",
                      "licenses": [{"expression": "MIT"}],
                      "properties": [{"name": "role", "value": "build toolchain, downloaded by scripts/with-zig.sh and checked against pinned SHA-256"}] +
                                    [{"name": f"sha256-{k}", "value": v} for k, v in sorted(sums.items())]})
    # The engine source is patched before it is built (scripts/engine-source.sh).
    patches = sorted((HERE / "engine-patches").glob("*.patch"))
    if patches:
        comps.append({"type": "library", "bom-ref": "engine-patches", "name": "ghostty-engine-patches",
                      "version": (HERE / "engine-patches" / "TREE").read_text().strip(), "licenses": [{"expression": "MIT"}],
                      "properties": [{"name": "base-commit", "value": (HERE / "engine-patches" / "COMMIT").read_text().strip()},
                                     {"name": "version-is", "value": "git tree hash of the patched engine source"}] +
                                    [{"name": f"sha256-{f.name}", "value": sha256(f)} for f in patches]})
    lock_hash = sha256(HERE / "Cargo.lock")
    rootp = pkgs[root]
    sbom = {"bomFormat": "CycloneDX", "specVersion": "1.5", "version": 1,
            "metadata": {"component": {"type": "application", "name": rootp["name"], "version": rootp["version"],
                                       "licenses": [{"expression": rootp.get("license") or "NOASSERTION"}]},
                         "tools": [{"name": "crates/seyal-core/scripts/supply-chain.py"}],
                         "properties": [{"name": "cargo-lock-sha256", "value": lock_hash},
                                        {"name": "target", "value": target() or "all platforms"}]},
            "components": comps}
    (out / "SBOM.cdx.json").write_text(json.dumps(sbom, indent=1, sort_keys=True) + "\n")
    lines = [f"Third-party components of {rootp['name']} {rootp['version']} ({len(comps)} crates). Generated from Cargo.lock {lock_hash}.\n"]
    for _, (text, who) in sorted(notices.items(), key=lambda kv: sorted(kv[1][1])[0]):
        lines.append("=" * 78 + "\nUsed by: " + ", ".join(sorted(who)) + "\n" + "=" * 78 + "\n" + text.strip() + "\n")
    (out / "THIRD_PARTY_NOTICES.txt").write_text("\n".join(lines))
    prov = {"schema": "seyal.provenance/1", "package": f"{rootp['name']} {rootp['version']}",
            "source": {"git_commit": run("git", "rev-parse", "HEAD"), "tree_dirty": bool(run("git", "status", "--porcelain", "--", ".")),
                       "cargo_lock_sha256": lock_hash},
            "toolchain": {"rustc": run("rustc", "-V"), "cargo": run("cargo", "-V"), "zig": run("zig", "version")},
            "host": {"os": platform.system(), "arch": platform.machine()},
            "target": target(),
            "built_at": os.environ.get("SOURCE_DATE_EPOCH"),
            "artifacts": {os.path.basename(b): sha256(b) for b in a.bin},
            "sbom_sha256": sha256(out / "SBOM.cdx.json"),
            "review": {"components_needing_license_review": review,
                       "independent_review": "not performed by this tool; reuse and distribution rights need a person's review before release"}}
    (out / "PROVENANCE.json").write_text(json.dumps(prov, indent=1, sort_keys=True) + "\n")
    print(f"{len(comps)} components, {len(notices)} distinct license texts, {len(review)} need review")
    for r in review:
        print(f"  REVIEW: {r['name']} {r['version']} {r['license']}")
    return 1 if (a.check and review) else 0


sys.exit(main())
