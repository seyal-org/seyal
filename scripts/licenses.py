#!/usr/bin/env python3
"""License inventory from `cargo metadata`. Usage: scripts/licenses.py <package-dir>... ; exits 1 on copyleft."""
import json, subprocess, sys, collections
BAD = ("GPL", "AGPL", "LGPL", "SSPL", "BUSL", "CC-BY-NC")
rc = 0
for d in sys.argv[1:]:
    m = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--manifest-path", f"{d}/Cargo.toml"]))
    c = collections.Counter(); bad = []
    for p in m["packages"]:
        lic = p.get("license") or "UNKNOWN"
        c[lic] += 1
        # An OR expression is acceptable when at least one alternative is permissive.
        alts = [a.strip() for a in lic.replace("(", "").replace(")", "").split(" OR ")]
        if all(any(b in a for b in BAD) for a in alts) or lic == "UNKNOWN":
            bad.append((p["name"], lic))
    print(f"{d}: {sum(c.values())} packages")
    for k, v in c.most_common(8): print(f"  {v:4d}  {k}")
    for n, l in bad: print(f"  REVIEW: {n} {l}"); rc = 1
sys.exit(rc)
