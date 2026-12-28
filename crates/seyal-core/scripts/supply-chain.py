#!/usr/bin/env python3
"""SBOM, third-party notices and build provenance for seyal-core, from the exact dependency
graph cargo resolved (Cargo.lock). Offline. Usage:
  supply-chain.py --out DIR [--bin PATH]... [--check]
  supply-chain.py --desktop --release-version VERSION --out DIR   desktop dependency inventory
  supply-chain.py --engine-notices FILE     only the licence texts of the terminal engine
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


def closure(root_dir=HERE, names=("seyal-core",)):
    # Only the dependencies of the platform being packaged: what its binaries contain, and what a
    # build for it has already put in the registry cache (another platform's crates are not there,
    # so the whole graph would need the network).
    base = ["cargo", "metadata", "--format-version", "1", "--locked"]
    t = target()
    if t:
        base += ["--filter-platform", t]
    try:
        # Offline first: the sources of a built tree are already in the registry cache.
        out = subprocess.check_output(base + ["--offline"], cwd=root_dir, stderr=subprocess.PIPE)
    except subprocess.CalledProcessError:
        try:
            out = subprocess.check_output(base, cwd=root_dir, stderr=subprocess.PIPE)
        except subprocess.CalledProcessError as e:
            sys.exit("cargo metadata failed:\n" + e.stderr.decode(errors="replace"))
    return resolved_closure(json.loads(out), root_dir, names)


def resolved_closure(metadata, root_dir, names):
    pk = {p["id"]: p for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    roots = []
    for name in names:
        manifest = (root_dir / "Cargo.toml" if root_dir == HERE
                    else root_dir / "crates" / name / "Cargo.toml").resolve()
        matches = [p["id"] for p in pk.values()
                   if p["name"] == name and pathlib.Path(p["manifest_path"]).resolve() == manifest]
        if len(matches) != 1:
            sys.exit(f"expected one local workspace package {name}, found {len(matches)}")
        roots.extend(matches)
    seen, stack, kinds = {}, list(roots), {r: {"normal"} for r in roots}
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
            kinds.setdefault(d["pkg"], set()).update(k or "normal" for k in ks if k != "dev")
            stack.append(d["pkg"])
    return roots[0], seen, kinds


def lock_checksums(lockfile=HERE / "Cargo.lock"):
    out, cur = {}, {}
    for line in lockfile.read_text().splitlines():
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


def named(c):
    """Name and version for the notices; a commit is shortened."""
    v = c["version"]
    return f"{c['name']} {v[:12] if len(v) == 40 else v}"


def engine_components():
    """The terminal engine and what is built into it, from engine-pin/: (component, licence texts)."""
    pin = HERE / "engine-pin"
    commit, tree = ((pin / n).read_text().strip() for n in ("COMMIT", "TREE"))
    packages = [l.split() for l in (pin / "PACKAGES").read_text().splitlines() if l and not l.startswith("#")]
    out = []
    for e in json.loads((pin / "components.json").read_text()):
        props = [{"name": "role", "value": "part of the terminal engine library" if e["role"] == "linked"
                  else "used to build the terminal engine, not in the binaries"}]
        version, url, sums = e.get("version", commit), e.get("url"), []
        if e["name"] == "ghostty":
            props += [{"name": "source", "value": f"{url} (built by scripts/engine-source.sh)"},
                      {"name": "release", "value": (pin / "VERSION").read_text().strip()},
                      {"name": "git-tree", "value": tree}]
        elif "package" in e:
            name, sha, _ = next(p for p in packages if p[0].startswith(e["package"]))
            url, sums = "https://deps.files.ghostty.org/" + name, [{"alg": "SHA-256", "content": sha}]
        else:
            props.append({"name": "source", "value": "vendored in the engine's own source"})
        c = {"type": "library", "bom-ref": f"engine:{e['name']}@{version}", "name": e["name"], "version": version,
             "scope": "required" if e["role"] == "linked" else "excluded", "licenses": [{"expression": e["license"]}],
             "properties": props, "externalReferences": [{"type": "vcs" if e["name"] == "ghostty" else "distribution" if sums else "website", "url": url}]}
        if sums:
            c["hashes"] = sums
        texts = [(pin / "licenses" / t).read_text() for t in e["texts"]]
        if e["role"] == "linked" and not texts:
            sys.exit(f"engine-pin/components.json: {e['name']} is linked but has no licence text")
        out.append((c, texts))
    return out


def engine_notices():
    lines = ["Licences of the terminal engine library and what is built into it.\n"]
    for c, texts in engine_components():
        if c["scope"] == "required":
            for t in texts:
                lines.append("=" * 78 + f"\n{named(c)} ({c['licenses'][0]['expression']})\n" + "=" * 78 + "\n" + t.strip() + "\n")
    return "\n".join(lines)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out")
    ap.add_argument("--engine-notices")
    ap.add_argument("--bin", action="append", default=[])
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--desktop", action="store_true")
    ap.add_argument("--release-version")
    a = ap.parse_args()
    if a.engine_notices:
        pathlib.Path(a.engine_notices).write_text(engine_notices())
        return 0
    if not a.out:
        ap.error("--out or --engine-notices is required")
    if a.desktop != bool(a.release_version):
        ap.error("--desktop and --release-version must be supplied together")
    out = pathlib.Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    root_dir = HERE.parent.parent if a.desktop else HERE
    lockfile = root_dir / "Cargo.lock"
    roots = ("seyal-term", "seyal-core") if a.desktop else ("seyal-core",)
    root, pkgs, kinds = closure(root_dir, roots)
    sums = lock_checksums(lockfile)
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
    # Code that is fetched and built outside cargo sits outside Cargo.lock: list it too.
    import re
    for c, texts in engine_components():
        comps.append(c)
        # What takes part in the build only is not in the binaries: no notice to ship.
        for text in texts if c["scope"] == "required" else []:
            notices.setdefault(hashlib.sha256(text.encode()).hexdigest(), [text, []])[1].append(f"{named(c)}")
    ws = (HERE / "scripts" / "with-zig.sh").read_text()
    zv = re.search(r"^VERSION=(\S+)", ws, re.M)
    if zv:
        sums = dict(re.findall(r"(\w+-\w+)\) sum=([0-9a-f]{64})", ws))
        comps.append({"type": "application", "bom-ref": f"zig@{zv.group(1)}", "name": "zig", "version": zv.group(1), "scope": "excluded",
                      "licenses": [{"expression": "MIT"}],
                      "properties": [{"name": "role", "value": "build toolchain, downloaded by scripts/with-zig.sh as a PyPI wheel and checked against pinned SHA-256"}] +
                                    [{"name": f"sha256-{k}", "value": v} for k, v in sorted(sums.items())]})
    lock_hash = sha256(lockfile)
    rootp = pkgs[root]
    product_name = "Seyal" if a.desktop else rootp["name"]
    product_version = a.release_version if a.desktop else rootp["version"]
    source_commit = run("git", "rev-parse", "HEAD", cwd=root_dir)
    sbom = {"bomFormat": "CycloneDX", "specVersion": "1.5", "version": 1,
            "metadata": {"component": {"type": "application", "name": product_name, "version": product_version,
                                       "licenses": [{"expression": rootp.get("license") or "NOASSERTION"}]},
                         "tools": [{"name": "crates/seyal-core/scripts/supply-chain.py"}],
                         "properties": [{"name": "cargo-lock-sha256", "value": lock_hash},
                                        {"name": "target", "value": target() or "all platforms"}]},
            "components": comps}
    if a.desktop:
        sbom["metadata"]["properties"] += [
            {"name": "source-commit", "value": source_commit or "unknown"},
            {"name": "inventory-scope", "value": "Cargo resolved target-filtered non-dev closure of seyal-term and seyal-core, plus pinned native engine and build tools"},
        ]
    (out / "SBOM.cdx.json").write_text(json.dumps(sbom, indent=1, sort_keys=True) + "\n")
    lines = [f"Third-party components of {product_name} {product_version} ({len(comps)} components). Generated from Cargo.lock {lock_hash} and engine-pin/.\n"]
    for _, (text, who) in sorted(notices.items(), key=lambda kv: sorted(kv[1][1])[0]):
        lines.append("=" * 78 + "\nUsed by: " + ", ".join(sorted(who)) + "\n" + "=" * 78 + "\n" + text.strip() + "\n")
    (out / "THIRD_PARTY_NOTICES.txt").write_text("\n".join(lines))
    prov = {"schema": "seyal.provenance/1", "package": f"{product_name} {product_version}",
            "source": {"git_commit": source_commit, "tree_dirty": bool(run("git", "status", "--porcelain", "--", ".", cwd=root_dir)),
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


if __name__ == "__main__":
    sys.exit(main())
