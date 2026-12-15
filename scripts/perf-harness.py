#!/usr/bin/env python3
"""Performance harness (F15): run workloads, store raw samples, compare against a matched baseline.

  python3 -I scripts/perf-harness.py run [--tree DIR] [--out FILE] [--samples N] [--warmup N]
                                         [--pty-bytes N | --full-fixture] [--panes 1,4,16,50]
                                         [--only a,b] [--startup-detail] [--inject-slowdown PCT]
  python3 -I scripts/perf-harness.py compare BASE.json CAND.json [--threshold 10] [--fail-on-regression]
  python3 -I scripts/perf-harness.py report RESULT.json
  python3 -I scripts/perf-harness.py selftest          (deterministic, no build, part of `make check`)

Results are JSON (schema seyal-perf/1): metadata plus, per workload, the raw samples, p50/p95/p99,
the owning process and a status (ok, failed, unsupported). Unsupported rows are recorded, never
dropped. Comparison refuses unmatched metadata (hardware, renderer class, mode, build, fixture).
The 10% threshold only reports "investigate"; the exit code stays 0 unless --fail-on-regression.
The full matrix is run once per milestone (docs/performance.md), not per PR. Details: docs/perf-harness.md.
"""
import argparse, json, math, os, platform, random, re, shutil, signal, subprocess, sys, tempfile, time

SCHEMA = "seyal-perf/1"
FIXTURE_BYTES = 200_000_000  # 200 MB decimal, NOT 200 MiB (209_715_200)
QUICK_BYTES = 4_000_000      # default short-run PTY fixture
PANE_SCALE = (1, 4, 16, 50)
# Fields that must be equal for two results to be comparable.
MATCH_KEYS = ("os", "arch", "cpu", "ncpu", "mem_bytes", "build_mode", "renderer_class", "mode", "fixture")
# Rows the harness cannot measure yet; recorded explicitly instead of omitted.
UNSUPPORTED = {
    "input_to_present_latency": "needs a visible-present timestamp hook in seyal-term (windowed client); headless --bench cannot prove it",
    "gpu_default_vs_high_performance": "adapter choice is not selectable from outside gpu.rs; needs a benchmark switch",
    "atlas_pressure_rebuild": "atlas occupancy/rebuild counters are not exported by seyal-term",
    "row_upload_bytes": "upload bytes are not exported (only row build/upload time in --bench)",
    "idle_redraw_wakeups": "needs a windowed run with a redraw/wakeup counter",
    "resize_latency": "needs a windowed client",
    "agent_update_load": "pending the F07 agent/service client contract",
    "ssh_output": "needs an authorized synthetic SSH target and the F10 remote path",
    "image_rendering": "needs a deterministic image fixture in the renderer bench",
    "software_renderer": "no software adapter run is wired; --bench requires a hardware adapter",
    "service_backed_terminal": "needs F07 (service client split); only the headless runtime is compared today",
    "leak_detection": "no leak detector in the harness; use make soak",
    "battery_proxy": "needs on-battery runs with powermetrics/energy counters",
}
# metric -> (unit, better) ; "lower" means smaller is better
BETTER = {"ms": "lower", "kib": "lower", "mib": "lower", "count": "lower", "mib_s": "higher"}


# ---- statistics -------------------------------------------------------------------------------
def percentile(sorted_vals, p):
    """Nearest-rank percentile (p in 0..100); deterministic, no interpolation."""
    if not sorted_vals:
        return None
    k = max(1, math.ceil(p / 100.0 * len(sorted_vals)))
    return sorted_vals[k - 1]


def summarize(samples):
    s = sorted(samples)
    n = len(s)
    if not n:
        return {"n": 0}
    mean = sum(s) / n
    sd = math.sqrt(sum((x - mean) ** 2 for x in s) / (n - 1)) if n > 1 else 0.0
    return {"n": n, "p50": percentile(s, 50), "p95": percentile(s, 95), "p99": percentile(s, 99),
            "min": s[0], "max": s[-1], "mean": mean, "stdev": sd, "cv_pct": (sd / mean * 100) if mean else 0.0}


def measure(work, samples, warmup, clock=time.perf_counter, scale=1000.0):
    """Run work() warmup+samples times; return the timed samples (ms by default). Warm-up is kept apart."""
    warm = []
    out = []
    for i in range(warmup + samples):
        t = clock()
        work()
        d = (clock() - t) * scale
        (warm if i < warmup else out).append(d)
    return warm, out


def make_row(metric, unit, owner, samples, warm=(), note=None):
    row = {"status": "ok", "unit": unit, "better": BETTER[unit], "owner": owner,
           "warmup": list(warm), "samples": list(samples), **summarize(samples)}
    if note:
        row["note"] = note
    return row


def failed(owner, reason):
    return {"status": "failed", "owner": owner, "reason": reason}


# ---- environment ------------------------------------------------------------------------------
def sh(cmd, **kw):
    try:
        return subprocess.run(cmd, capture_output=True, text=True, timeout=kw.pop("timeout", 30), **kw).stdout.strip()
    except (OSError, subprocess.SubprocessError):
        return ""


def metadata(tree, mode, fixture, renderer_class):
    meta = {"schema": SCHEMA, "date": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "commit": sh(["git", "-C", tree, "rev-parse", "HEAD"]) or "unknown",
            "tree_dirty_tracked": len(sh(["git", "-C", tree, "status", "--porcelain", "--untracked-files=no"]).splitlines()),
            "os": platform.system(), "os_version": platform.mac_ver()[0] or platform.release(), "arch": platform.machine(),
            "build_mode": "release (cargo build --release --locked)", "mode": mode, "fixture": fixture,
            "renderer_class": renderer_class, "python": platform.python_version(),
            "rustc": sh(["rustc", "-V"], cwd=tree), "cargo_lock_sha256": sh(["shasum", "-a", "256", os.path.join(tree, "Cargo.lock")]).split(" ")[0],
            "loadavg_at_start": list(os.getloadavg()), "refresh_hz": None, "gpu": {"adapter": None, "backend": None, "driver": None, "hardware": None}}
    if platform.system() == "Darwin":
        meta["cpu"] = sh(["sysctl", "-n", "machdep.cpu.brand_string"])
        meta["ncpu"] = int(sh(["sysctl", "-n", "hw.ncpu"]) or 0)
        meta["mem_bytes"] = int(sh(["sysctl", "-n", "hw.memsize"]) or 0)
        meta["power"] = sh(["pmset", "-g", "batt"]).splitlines()[0] if sh(["pmset", "-g", "batt"]) else None
    else:
        meta["cpu"] = (re.search(r"model name\s*:\s*(.*)", open("/proc/cpuinfo").read()).group(1)
                       if os.path.exists("/proc/cpuinfo") and "model name" in open("/proc/cpuinfo").read() else platform.processor())
        meta["ncpu"] = os.cpu_count() or 0
        meta["mem_bytes"] = os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") if hasattr(os, "sysconf") else 0
        meta["power"] = None
    return meta


# ---- workloads (real processes) ---------------------------------------------------------------
def kv(text):
    return dict(l.split("=", 1) for l in text.splitlines() if "=" in l)


def pty_flood(ctx):
    """PTY marker detection and child exit are separate rows; no GPU involved."""
    exe = os.path.join(ctx["bin"], "examples", "pty_flood")
    if not os.path.exists(exe):
        return {"pty_marker_visible": failed("seyal-core Session", f"{os.path.relpath(exe)} not built")}
    marker, drain, tput, bad = [], [], [], []
    for i in range(ctx["warmup"] + ctx["samples"]):
        p = subprocess.run([exe, "--bytes", str(ctx["pty_bytes"]), "--timeout-secs", "120"], capture_output=True, text=True, env=ctx["env"])
        d = kv(p.stdout)
        if p.returncode != 0 or d.get("status") != "ok":
            bad.append(f"run {i}: rc={p.returncode} status={d.get('status')} stage={d.get('last_stage')}")
            continue
        if i >= ctx["warmup"]:
            marker.append(float(d["marker_visible_ms"])); drain.append(float(d["drain_exit_ms"])); tput.append(float(d["throughput_mib_s"]))
    if bad:
        return {k: failed("seyal-core Session", "; ".join(bad)) for k in ("pty_marker_visible", "pty_child_exit", "pty_throughput")}
    o = "seyal-core Session (embedded PTY + VT engine)"
    note = f"{ctx['pty_bytes']} bytes (decimal) at 80x24; the marker is the last output, so marker and exit are close by construction"
    return {"pty_marker_visible": make_row("m", "ms", o, marker, note=note), "pty_child_exit": make_row("m", "ms", o, drain, note=note),
            "pty_throughput": make_row("m", "mib_s", o, tput, note=note)}


STARTUP_DETAIL = {
    "service_spawn": ("ms", "harness (daemon Popen duration)"),
    "service_socket_last_absent": ("ms", "daemon (launch to lower bound on socket publication)"),
    "service_socket_first_present": ("ms", "daemon (launch to upper bound on socket publication)"),
    "service_status_total": ("ms", "harness + daemon (all status processes, including successful one)"),
    "service_status_success": ("ms", "harness + daemon (successful status process, including spawn and IPC)"),
    "service_poll_wait": ("ms", "harness (actual time in retry sleeps)"),
    "service_status_attempts": ("count", "harness (status processes launched)"),
}


def start_service(ctx, detail=None):
    sock = ctx["env"]["SEYAL_SOCKET"]
    if os.path.exists(sock):
        os.unlink(sock)
    t = time.perf_counter()
    proc = subprocess.Popen([os.path.join(ctx["bin"], "seyald"), sock], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=ctx["env"])
    try:
        if detail is not None:
            spawn_ms = (time.perf_counter() - t) * 1000
            last_absent, first_present = t, None
            status_ms, wait_ms, attempts = 0.0, 0.0, 0
        while True:
            if detail is not None:
                if first_present is None:
                    before_check = time.perf_counter()
                    if os.path.exists(sock):
                        first_present = time.perf_counter()
                    else:
                        last_absent = before_check
                probe_start = time.perf_counter()
            status = subprocess.run([os.path.join(ctx["bin"], "seyald"), "--status", sock], capture_output=True, env=ctx["env"])
            if detail is not None:
                probe_end = time.perf_counter()
                probe_ms = (probe_end - probe_start) * 1000
                status_ms += probe_ms
                attempts += 1
            if status.returncode == 0:
                break
            if proc.poll() is not None or time.perf_counter() - t > 30:
                raise RuntimeError("seyald did not become ready")
            if detail is not None:
                sleep_start = time.perf_counter()
            time.sleep(0.01)
            if detail is not None:
                wait_ms += (time.perf_counter() - sleep_start) * 1000
        end = time.perf_counter() if detail is None else probe_end
        if detail is not None:
            # A successful probe is itself an upper bound if the socket appeared during that probe.
            detail.update(service_spawn=spawn_ms,
                          service_socket_last_absent=(last_absent - t) * 1000,
                          service_socket_first_present=((end if first_present is None else first_present) - t) * 1000,
                          service_status_total=status_ms, service_status_success=probe_ms,
                          service_poll_wait=wait_ms, service_status_attempts=attempts)
        return proc, (end - t) * 1000
    except BaseException:
        stop_service(proc)
        raise


def stop_service(proc):
    if proc.poll() is not None:
        return
    for kid in sh(["pgrep", "-P", str(proc.pid)]).split():  # pane children must not outlive the service
        try:
            os.kill(int(kid), signal.SIGKILL)
        except OSError:
            pass
    proc.send_signal(signal.SIGTERM)
    try:
        proc.wait(10)
    except subprocess.TimeoutExpired:
        proc.kill(); proc.wait()


def service_startup(ctx):
    detailed = ctx["startup_detail"]
    cold, warm = [], []
    try:
        for i in range(ctx["warmup"] + ctx["samples"]):
            detail = {} if detailed else None
            proc, ms = start_service(ctx, detail)
            stop_service(proc)
            (cold if i == 0 else warm).append({"service_startup": ms, **(detail or {})})
    except (OSError, RuntimeError) as e:
        return {"service_startup": failed("seyald", str(e))}
    # The first start is the cold start and is kept separately; later ones are the warm samples.
    if not warm:
        warm, cold = cold, []
    metrics = {"service_startup": ("ms", "seyald (spawn to answering --status; includes the 10 ms poll)")}
    if detailed:
        metrics.update(STARTUP_DETAIL)
    return {key: make_row(key, unit, owner, [s[key] for s in warm], warm=[s[key] for s in cold],
                          note="warmup field = first start when multiple starts are sampled")
            for key, (unit, owner) in metrics.items()}


def ps_kib(pid):
    out = sh(["ps", "-o", "rss=", "-p", str(pid)])
    return int(out) if out.strip().isdigit() else 0


def children_kib(pid):
    kids = sh(["pgrep", "-P", str(pid)]).split()
    return sum(ps_kib(k) for k in kids), len(kids)


def service_ipc_and_scale(ctx):
    ctl = os.path.join(ctx["bin"], "seyalctl")
    rows = {}
    try:
        proc, _ = start_service(ctx)
    except RuntimeError as e:
        return {"ctl_roundtrip": failed("seyald", str(e))}
    try:
        def call():
            subprocess.run([ctl, "session.list"], capture_output=True, env=ctx["env"], check=True)
        _, ms = measure(call, ctx["samples"], ctx["warmup"])
        rows["ctl_roundtrip"] = make_row("m", "ms", "seyalctl process + seyald (client spawn is included; not a pure IPC latency)", ms)
        base = ps_kib(proc.pid)
        have = 0
        for n in ctx["panes"]:
            while have < n:
                params = json.dumps({"argv": ["/bin/sh", "-c", "sleep 100000"]})
                r = subprocess.run([ctl, "--json", "session.create", params], capture_output=True, env=ctx["env"])
                if r.returncode != 0:
                    rows[f"scale_{n}_panes"] = failed("seyald", f"session.create failed at pane {have + 1}: {r.stderr.decode()[-200:]}")
                    return rows
                have += 1
            time.sleep(0.3)
            svc = ps_kib(proc.pid)
            kids, nk = children_kib(proc.pid)
            rows[f"scale_{n}_panes_service_rss"] = make_row("m", "kib", "seyald", [svc], note=f"{n} panes; baseline with 0 panes {base} KiB; per-pane increment {(svc - base) / n:.0f} KiB")
            rows[f"scale_{n}_panes_children_rss"] = make_row("m", "kib", "pane child processes (direct children of seyald)", [kids], note=f"{nk} children found")
    finally:
        stop_service(proc)
    return rows


def term_bench(ctx):
    """seyal-term --bench (GPU). Hardware adapter only; otherwise recorded as unsupported."""
    exe = os.path.join(ctx["bin"], "seyal-term")
    if not os.path.exists(exe):
        return {"gpu_frame": failed("seyal-term", f"{os.path.relpath(exe)} not built")}
    runs = []
    for i in range(ctx["warmup"] + ctx["samples"]):
        try:
            p = subprocess.run([exe, "--bench"], capture_output=True, text=True, env=ctx["env"], timeout=300)
        except subprocess.TimeoutExpired:
            return {"gpu_frame": failed("seyal-term", "--bench timed out after 300 s")}
        d = kv(p.stdout)
        if p.returncode != 0 or d.get("hardware_gpu") != "true":
            return {"gpu_frame": {"status": "unsupported", "owner": "seyal-term",
                                  "reason": f"--bench exit {p.returncode}; adapter={d.get('adapter_device_type', 'none')}; no hardware adapter, hardware GPU rows not measured"}}
        if i >= ctx["warmup"]:
            runs.append(d)
    ctx["gpu"] = {"adapter": runs[0].get("adapter_name"), "backend": runs[0].get("adapter_backend"), "driver": None, "hardware": True}
    o = "seyal-term headless bench (CPU build/submit and GPU completion; not visible latency)"
    keys = {"gpu_frame_cpu": ("frame_cpu_ms_mean", "ms"), "gpu_row_build_upload": ("frame_row_build_upload_ms_mean", "ms"),
            "gpu_encode_submit": ("frame_encode_submit_ms_mean", "ms"), "gpu_submit_to_completion": ("gpu_submit_to_completion_ms_mean", "ms"),
            "term_startup_ready": ("startup_ms", "ms"), "term_rss_peak": ("rss_peak_mib", "mib")}
    return {name: make_row("m", unit, o, [float(r[k]) for r in runs]) for name, (k, unit) in keys.items()}


def synthetic(ctx):
    """Fixed CPU work; --inject-slowdown multiplies the work to prove detection on a real run."""
    reps = int(400000 * (1 + ctx["slowdown"] / 100.0))
    def work():
        x = 0
        for i in range(reps):
            x = (x * 31 + i) & 0xFFFFFFFF
    _, ms = measure(work, ctx["samples"], ctx["warmup"])
    return {"synthetic_cpu": make_row("m", "ms", "harness process (deterministic fixed loop; validates the harness, not Seyal)", ms,
                                      note=f"slowdown injected: {ctx['slowdown']}%")}


WORKLOADS = {"pty": pty_flood, "startup": service_startup, "service": service_ipc_and_scale, "gpu": term_bench, "synthetic": synthetic}


def clean_env(priv):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("SEYAL_", "XDG_"))}
    env.update(HOME=priv + "/h", XDG_RUNTIME_DIR=priv, XDG_STATE_HOME=priv + "/st", SEYAL_STATE_DIR=priv + "/st", SEYAL_SOCKET=priv + "/core.sock")
    return env


def cmd_run(a):
    tree = os.path.abspath(a.tree)
    bytes_ = FIXTURE_BYTES if a.full_fixture else a.pty_bytes
    only = a.only.split(",") if a.only else ["pty", "startup", "service", "gpu"]
    priv = tempfile.mkdtemp(prefix="sph.")
    os.chmod(priv, 0o700)
    env = clean_env(priv)
    os.makedirs(env["HOME"]); os.makedirs(env["SEYAL_STATE_DIR"])
    ctx = {"bin": os.path.join(tree, "target", "release"), "env": env, "samples": a.samples, "warmup": a.warmup, "pty_bytes": bytes_,
           "panes": [int(x) for x in a.panes.split(",")], "slowdown": a.inject_slowdown, "gpu": None,
           "startup_detail": a.startup_detail}
    fixture = f"pty_bytes={bytes_};panes={a.panes};samples={a.samples}"
    results = {}
    try:
        for name in only:
            if name not in WORKLOADS:
                sys.exit(f"unknown workload {name}; choose from {','.join(WORKLOADS)}")
            results.update(WORKLOADS[name](ctx))
    finally:
        shutil.rmtree(priv, ignore_errors=True)
    for k, why in UNSUPPORTED.items():
        results.setdefault(k, {"status": "unsupported", "owner": "n/a", "reason": why})
    meta = metadata(tree, "standalone (embedded runtime) and headless service, measured separately by row", fixture,
                    "hardware" if ctx["gpu"] else "none (no renderer measured)")
    if ctx["gpu"]:
        meta["gpu"] = ctx["gpu"]
    meta["pty_fixture_bytes_full"] = FIXTURE_BYTES
    meta["pane_scale_platform_limit"] = "50 shell panes created through seyalctl; documented limit = whatever session.create accepts"
    doc = {"meta": meta, "workloads": results}
    out = a.out or os.path.join(tree, "target", "perf", f"harness-{meta['commit'][:12]}-{time.strftime('%Y%m%dT%H%M%S')}.json")
    os.makedirs(os.path.dirname(out), exist_ok=True)
    with open(out, "w") as f:
        json.dump(doc, f, indent=1)
    print(render_report(doc)); print(f"\nraw results: {out}")
    return 1 if any(r["status"] == "failed" for r in results.values()) else 0


# ---- compare / report -------------------------------------------------------------------------
def compare(base, cand, threshold=10.0):
    """Return (rows, mismatches). Matched-metadata check first; rows only for ok/ok metrics."""
    mism = [f"{k}: baseline={base['meta'].get(k)!r} candidate={cand['meta'].get(k)!r}" for k in MATCH_KEYS if base["meta"].get(k) != cand["meta"].get(k)]
    rows = []
    for name in sorted(set(base["workloads"]) | set(cand["workloads"])):
        b, c = base["workloads"].get(name), cand["workloads"].get(name)
        if b and b["status"] == "ok" and (not c or c["status"] == "failed"):
            rows.append({"metric": name, "verdict": "investigate", "reason": "candidate failed/stalled" if c else "candidate failed/stalled (row missing)"})
            continue
        if not b or not c or b["status"] != "ok" or c["status"] != "ok":
            st = "missing" if not b or not c else f"not comparable ({b['status']}/{c['status']})"
            rows.append({"metric": name, "verdict": st})
            continue
        if not b["p50"]:
            rows.append({"metric": name, "verdict": "not comparable (baseline p50 is 0)"})
            continue
        diff = c["p50"] - b["p50"]
        pct = diff / b["p50"] * 100
        worse = pct if b["better"] == "lower" else -pct
        verdict = "investigate" if worse >= threshold else ("improved" if worse <= -threshold else "within threshold")
        inside = verdict == "investigate" and b["min"] <= c["p50"] <= b["max"]
        noisy = max(b["cv_pct"], c["cv_pct"]) >= threshold / 2
        rows.append({"metric": name, "unit": b["unit"], "base_p50": b["p50"], "cand_p50": c["p50"], "diff": diff, "pct": pct, "verdict": verdict, "inside_baseline_spread": inside,
                     "noisy": noisy, "base_cv_pct": b["cv_pct"], "cand_cv_pct": c["cv_pct"], "n": (b["n"], c["n"]), "direction": "worse" if worse > 0 else "better"})
    return rows, mism


def render_compare(rows, mism, threshold):
    out = [f"# Comparison (investigation threshold {threshold:g}%, report only)"]
    if mism:
        out += ["", "NOT MATCHED, no comparison made:"] + [f"- {m}" for m in mism]
        return "\n".join(out)
    out += ["", "| metric | unit | base p50 | cand p50 | diff | % | n | noise (cv%) | verdict |", "|---|---|---|---|---|---|---|---|---|"]
    for r in rows:
        if "unit" not in r:
            out.append(f"| {r['metric']} | | | | | | | | {r['verdict']}{' (' + r['reason'] + ')' if r.get('reason') else ''} |")
        else:
            out.append(f"| {r['metric']} | {r['unit']} | {r['base_p50']:.2f} | {r['cand_p50']:.2f} | {r['diff']:+.2f} | {r['pct']:+.1f} | {r['n'][0]}/{r['n'][1]} | "
                       f"{r['base_cv_pct']:.1f}/{r['cand_cv_pct']:.1f}{' noisy' if r['noisy'] else ''} | {r['verdict']} ({r['direction']}){' (inside baseline spread; rerun)' if r['inside_baseline_spread'] else ''} |")
    return "\n".join(out)


def render_report(doc):
    m = doc["meta"]
    out = [f"# Performance results {m['commit'][:12]} ({m['date']})", "",
           f"- {m['os']} {m['os_version']} {m['arch']}, {m['cpu']}, {m['ncpu']} cpus, {m['mem_bytes']} bytes RAM, power: {m.get('power')}",
           f"- {m['rustc']}, {m['build_mode']}, lock {m['cargo_lock_sha256'][:12]}, dirty tracked files: {m['tree_dirty_tracked']}",
           f"- renderer class: {m['renderer_class']}; gpu: {m['gpu']}; refresh Hz: {m['refresh_hz']}",
           f"- mode: {m['mode']}; fixture: {m['fixture']}", "",
           "| workload | status | owner | unit | n | p50 | p95 | p99 | stdev |", "|---|---|---|---|---|---|---|---|---|"]
    for k, r in sorted(doc["workloads"].items()):
        if r["status"] == "ok":
            out.append(f"| {k} | ok | {r['owner']} | {r['unit']} | {r['n']} | {r['p50']:.2f} | {r['p95']:.2f} | {r['p99']:.2f} | {r['stdev']:.2f} |")
        else:
            out.append(f"| {k} | {r['status']} | {r['owner']} | | | | | | {r.get('reason', '')} |")
    return "\n".join(out)


def load(path):
    with open(path) as f:
        d = json.load(f)
    if d.get("meta", {}).get("schema") != SCHEMA:
        sys.exit(f"{path}: not a {SCHEMA} result")
    return d


# ---- self-test (deterministic) ----------------------------------------------------------------
def selftest():
    fails = []
    def check(cond, what):
        if not cond:
            fails.append(what)
    check(FIXTURE_BYTES == 200_000_000 and FIXTURE_BYTES != 200 * 1024 * 1024, "fixture is 200 MB decimal")
    s = list(range(1, 101))
    check((percentile(s, 50), percentile(s, 95), percentile(s, 99)) == (50, 95, 99), "nearest-rank percentiles")
    check(percentile([7], 99) == 7 and percentile([], 50) is None, "percentile edge cases")
    # scripted clock: each work() call takes exactly the scripted duration
    seq = iter([0.0, 0.5, 0.5, 0.6, 0.6, 0.9, 0.9, 1.0])
    warm, out = measure(lambda: None, 3, 1, clock=lambda: next(seq))
    check(len(warm) == 1 and len(out) == 3 and abs(warm[0] - 500) < 1e-9, "warm-up kept apart from samples")

    from unittest.mock import Mock, patch
    proc = Mock()
    proc.poll.return_value = None
    probes = [Mock(returncode=3), Mock(returncode=0)]
    ticks_ms = [0, 1, 2, 3, 7, 8, 9, 19, 20, 21, 22, 25]
    detail = {}
    ctx = {"bin": "/bin", "env": {"SEYAL_SOCKET": "/socket"}}
    with (patch.object(subprocess, "Popen", return_value=proc),
          patch.object(subprocess, "run", side_effect=probes),
          patch.object(os.path, "exists", side_effect=[False, False, True]),
          patch.object(time, "perf_counter", side_effect=[t / 1000 for t in ticks_ms]),
          patch.object(time, "sleep") as sleep):
        _, total = start_service(ctx, detail)
    check(total == 25 and {k: round(v) for k, v in detail.items()} == dict(zip(STARTUP_DETAIL, [1, 2, 21, 7, 3, 10, 2])),
          "startup details account for spawn, socket bounds, probes and retry sleep")
    check(sleep.call_args_list == [((0.01,), {})], "startup detail retains the historical retry interval")
    probe_error = OSError("could not launch the status probe")
    with (patch.object(subprocess, "Popen", return_value=proc),
          patch.object(subprocess, "run", side_effect=probe_error),
          patch.object(os.path, "exists", return_value=False),
          patch(f"{__name__}.stop_service") as stop):
        try:
            start_service(ctx)
        except OSError as e:
            check(e is probe_error, "startup propagates the original probe error")
        else:
            check(False, "startup reports probe failure")
        check(stop.call_args_list == [((proc,), {})], "startup stops the daemon after an exceptional probe")

    def doc(samples, owner="p", unit="ms", meta_over=None):
        meta = {k: "x" for k in MATCH_KEYS}
        meta.update(meta_over or {})
        return {"meta": meta, "workloads": {"lat": make_row("lat", unit, owner, samples),
                                            "gone": {"status": "unsupported", "owner": "n/a", "reason": "r"}}}
    lat = lambda b, c: next(r for r in compare(b, c)[0] if r['metric'] == 'lat')
    rng = random.Random(20260101)
    noise = lambda mu, n=30: [rng.gauss(mu, mu * 0.02) for _ in range(n)]
    base = doc(noise(100))
    # variance: 200 repeated identical-population runs never go red
    red = sum(1 for _ in range(200) if lat(base, doc(noise(100)))["verdict"] == "investigate")
    check(red == 0, f"no false positives over repeated runs (got {red}/200)")
    rows, mism = compare(base, doc([x * 1.15 for x in noise(100)]))
    rows = [r for r in rows if r['metric'] == 'lat'] + rows
    check(not mism and rows[0]["verdict"] == "investigate" and rows[0]["direction"] == "worse", "injected 15% slowdown detected")
    check(lat(base, doc([x * 1.07 for x in noise(100)]))["verdict"] == "within threshold", "7% change stays under threshold")
    check(lat(base, doc([x * 0.8 for x in noise(100)]))["verdict"] == "improved", "improvement not flagged as regression")
    tb, tc = doc(noise(80), unit="mib_s"), doc([x * 0.8 for x in noise(80)], unit="mib_s")
    check(lat(tb, tc)["verdict"] == "investigate", "throughput drop is a regression (higher is better)")
    check(compare(base, doc(noise(100), meta_over={"renderer_class": "software"}))[1], "unmatched renderer class refused")
    check(compare(base, doc(noise(100), meta_over={"mode": "service"}))[1], "unmatched mode refused")
    # inside-spread regression stays investigate and is flagged as such
    wide = doc([80, 90, 100, 110, 120] * 6)
    sp = lat(wide, doc([112.0] * 6))
    check(sp["verdict"] == "investigate" and sp["inside_baseline_spread"] is True, "regression inside baseline spread is not hidden")
    check("inside baseline spread; rerun" in render_compare(*compare(wide, doc([112.0] * 6)), 10.0), "spread note printed")
    # candidate failed/missing where baseline ok is investigate
    bad = doc(noise(100)); bad["workloads"]["lat"] = failed("p", "stalled")
    check(lat(base, bad)["verdict"] == "investigate", "failed candidate row is investigate")
    gone = doc(noise(100)); del gone["workloads"]["lat"]
    check(next(r for r in compare(base, gone)[0] if r["metric"] == "lat")["verdict"] == "investigate", "missing candidate row is investigate")
    z = doc([0.0] * 5)
    check("not comparable" in lat(z, doc(noise(100)))["verdict"], "zero baseline not comparable")
    check("leak_detection" in UNSUPPORTED, "leak detection recorded unsupported")
    os.environ["SEYAL_CONFIG"] = "x"; os.environ["XDG_DATA_HOME"] = "x"
    e = clean_env("/p")
    del os.environ["SEYAL_CONFIG"], os.environ["XDG_DATA_HOME"]
    check("SEYAL_CONFIG" not in e and "XDG_DATA_HOME" not in e and e["SEYAL_SOCKET"] == "/p/core.sock", "private env drops SEYAL_/XDG_ inheritance")
    check(rows and any(r["metric"] == "gone" and "not comparable" in r["verdict"] for r in rows), "unsupported rows kept, not compared")
    check(all(r["status"] == "unsupported" for r in [{"status": "unsupported"}]) and len(UNSUPPORTED) >= 10, "unsupported matrix is explicit")
    # hardware GPU and software fallback are separate by construction
    check(compare(doc(noise(1), meta_over={"renderer_class": "hardware"}), doc(noise(1), meta_over={"renderer_class": "software"}))[1], "hardware vs software never merged")
    check("lat" in render_report({"meta": {**{k: "x" for k in MATCH_KEYS}, "commit": "c" * 40, "date": "d", "os_version": "1", "cpu": "c", "ncpu": 1, "mem_bytes": 1,
                                             "power": None, "rustc": "r", "cargo_lock_sha256": "0" * 64, "tree_dirty_tracked": 0, "gpu": {}, "refresh_hz": None},
                                   "workloads": base["workloads"]}), "report renders")
    check(json.loads(json.dumps(base)) == base, "results round-trip as JSON")
    if fails:
        print("selftest FAILED:\n  " + "\n  ".join(fails), file=sys.stderr)
        return 1
    print("perf-harness selftest ok")
    return 0


def main():
    p = argparse.ArgumentParser(description="Seyal performance harness (F15)")
    sub = p.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run")
    r.add_argument("--tree", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
    r.add_argument("--out"); r.add_argument("--samples", type=int, default=5); r.add_argument("--warmup", type=int, default=1)
    r.add_argument("--pty-bytes", type=int, default=QUICK_BYTES); r.add_argument("--full-fixture", action="store_true", help="exactly 200,000,000 bytes (milestone close)")
    r.add_argument("--panes", default=",".join(map(str, PANE_SCALE))); r.add_argument("--only", help="comma list of: " + ",".join(WORKLOADS))
    r.add_argument("--startup-detail", action="store_true", help="record socket publication bounds and status probe costs for startup")
    r.add_argument("--inject-slowdown", type=float, default=0.0, help="percent extra work in the synthetic workload (harness validation)")
    c = sub.add_parser("compare"); c.add_argument("base"); c.add_argument("cand"); c.add_argument("--threshold", type=float, default=10.0)
    c.add_argument("--fail-on-regression", action="store_true", help="exit 1 on 'investigate' (off by default: report only)")
    rp = sub.add_parser("report"); rp.add_argument("result")
    sub.add_parser("selftest")
    a = p.parse_args()
    if a.cmd == "run":
        return cmd_run(a)
    if a.cmd == "selftest":
        return selftest()
    if a.cmd == "report":
        print(render_report(load(a.result))); return 0
    rows, mism = compare(load(a.base), load(a.cand), a.threshold)
    print(render_compare(rows, mism, a.threshold))
    if mism:
        return 3
    return 1 if a.fail_on_regression and any(x["verdict"] == "investigate" for x in rows) else 0


if __name__ == "__main__":
    sys.exit(main())
