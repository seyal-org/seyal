#!/usr/bin/env python3
"""Performance harness (F15): run workloads, store raw samples, compare against a matched baseline.

  python3 -I scripts/perf-harness.py run [--tree DIR] [--out FILE] [--samples N] [--warmup N]
                                         [--pty-bytes N | --full-fixture] [--panes 1,4,16,50]
                                         [--only a,b] [--inject-slowdown PCT]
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
# Row for a latency result taken with an output-load pane (never mixed with the quiet-window row).
LATENCY_UNDER_OUTPUT = "input_to_visible_latency_under_output"
# Fields that must be equal for two results to be comparable.
MATCH_KEYS = ("os", "arch", "cpu", "ncpu", "mem_bytes", "build_mode", "renderer_class", "mode", "fixture", "refresh_hz")
# Rows the harness cannot measure yet; recorded explicitly instead of omitted.
UNSUPPORTED = {
    "input_to_visible_latency": "not run: needs the opt-in seyal-latency-bench helper (docs/perf-harness.md, Input-to-visible latency) and `run --only latency --latency-result result.json`; no number is recorded without that file",
    "input_to_present_latency": "seyal-term logs key press to presentation-queue time (SEYAL_PERF_TRACE, key_to_next_present_queued_us), but nothing here injects real key events, and queued is not visible on the panel; needs an OS-level injector and an external capture",
    "gpu_default_vs_high_performance": "adapter choice is not selectable from outside gpu.rs; needs a benchmark switch",
    "atlas_pressure_rebuild": "atlas occupancy/rebuild counters are not exported by seyal-term",
    "row_upload_bytes": "upload bytes are not exported (only row build/upload time in --bench)",
    "idle_wakeups": "frames are counted (window workload); OS wakeups and energy are not",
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
BETTER = {"pct": "lower", "ms": "lower", "kib": "lower", "mib": "lower", "count": "lower", "mib_s": "higher"}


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


def start_service(ctx):
    sock = ctx["env"]["SEYAL_SOCKET"]
    if os.path.exists(sock):
        os.unlink(sock)
    t = time.perf_counter()
    proc = subprocess.Popen([os.path.join(ctx["bin"], "seyald"), sock], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=ctx["env"])
    while subprocess.run([os.path.join(ctx["bin"], "seyald"), "--status", sock], capture_output=True, env=ctx["env"]).returncode != 0:
        if proc.poll() is not None or time.perf_counter() - t > 30:
            stop_service(proc)
            raise RuntimeError("seyald did not become ready")
        time.sleep(0.01)
    return proc, (time.perf_counter() - t) * 1000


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
    cold, warm = [], []
    try:
        for i in range(ctx["warmup"] + ctx["samples"]):
            proc, ms = start_service(ctx)
            stop_service(proc)
            (cold if i == 0 else warm).append(ms)
    except RuntimeError as e:
        return {"service_startup": failed("seyald", str(e))}
    # The first start is the cold start and is kept separately; later ones are the warm samples.
    if not warm:
        warm, cold = cold, []
    row = make_row("m", "ms", "seyald (spawn to answering --status; includes the 10 ms poll)", warm, warm=cold, note="warmup field = cold first start (empty with --warmup 0)")
    return {"service_startup": row}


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


def window_launch(ctx, label="window", args=("--local",), idle=True, before=None, after=None, sock=None, marks=()):
    """Native window (`seyal-term --local`): launch phases, idle redraws, CPU and RSS from the window's own
    SEYAL_PERF_TRACE timeline. The first launch is kept in the warm-up field (same state dir, disk cache not purged).
    Times are the window's own clock plus the exec gap before it starts; they end at the frame handed to the
    presentation queue, which is not proof that pixels are visible. A sample whose trace is incomplete or whose
    window could not draw (occluded surface, locked console) is excluded and listed under invalid_samples."""
    exe = os.path.join(ctx["bin"], "seyal-term")
    if not os.path.exists(exe):
        return {f"{label}_launch": failed("seyal-term", f"{os.path.relpath(exe)} not built")}
    cols = {k: [] for k in ("process_start", "window_visible", "gpu_ready", "first_shell_content", *marks)}
    cols["daemon_socket_published"] = [] if sock else None
    if not sock:
        del cols["daemon_socket_published"]
    cold = {k: [] for k in cols}
    idle_rows = {"redraws": [], "cpu": [], "rss": []}
    invalid = []
    for i in range(ctx["warmup"] + ctx["samples"]):
        why = unsuitable_session()
        if why:
            invalid.append({"launch": i, "reason": why})
            continue
        if before:
            before(i)
        trace = os.path.join(ctx["env"]["HOME"], f"trace-{label}-{i}.jsonl")
        if os.path.exists(trace):  # the window never truncates an existing trace, so a stale one would be read as fresh
            os.unlink(trace)
        env = dict(ctx["env"], SEYAL_PERF_TRACE=trace)
        spawned = time.time_ns()
        errfile = os.path.join(ctx["env"]["HOME"], f"stderr-{label}-{i}.txt")
        with open(errfile, "w") as err:
            proc = subprocess.Popen([exe, *args], env=env, stdout=subprocess.DEVNULL, stderr=err)
        published = []
        if sock:
            import threading
            def watch():
                while not published and proc.poll() is None and time.time_ns() - spawned < 30e9:
                    if os.path.exists(sock):
                        published.append(time.time_ns())
                        return
                    time.sleep(0.001)
            threading.Thread(target=watch, daemon=True).start()
        t0 = t1 = 0
        rss = 0.0
        c0 = c1 = 0.0
        measured = alive_at_end = False
        try:
            deadline = time.time() + 30
            while time.time() < deadline and "first_shell_content" not in read_trace(trace)["events"]:
                time.sleep(0.05)
            if "first_shell_content" in read_trace(trace)["events"]:
                if idle:
                    time.sleep(ctx["settle_s"])  # startup work (service thread, registration) is not idle
                    t0, c0 = time.time_ns(), cpu_seconds(proc.pid)
                    time.sleep(ctx["idle_s"])
                    t1, c1 = time.time_ns(), cpu_seconds(proc.pid)
                    rss = ps_kib(proc.pid) / 1024.0
                else:
                    time.sleep(0.2)  # let the writer flush; launch phases only
                    t0, t1, c0, c1, rss = 0, 1, 0.0, 0.0, 1.0
                alive_at_end = proc.poll() is None
                measured = t1 > t0
        finally:
            proc.terminate()
            cpu_ms = reap(proc)
        if after:
            after(i)
        tr = read_trace(trace)  # after exit: the whole file, judged once
        problems = list(tr["problems"])
        if "first_shell_content" not in tr["events"]:
            problems.append("no first_shell_content within 30 s")
        elif not measured:
            problems.append("first_shell_content arrived too late for an idle measurement")
        elif not alive_at_end or c0 is None or c1 is None or c1 < c0 or rss <= 0:
            problems.append("window process exited or could not be sampled during the idle period")
        try:
            # The trace cannot record its own write failure; the process says so on stderr.
            if any("perf trace" in line for line in open(errfile)):
                problems.append("the trace writer reported a failure on stderr")
        except OSError:
            problems.append("stderr not captured")
        if problems:
            # Keep what a hang or crash left behind: the last marks and the stderr tail travel with the result.
            ev = sorted(tr["events"].items(), key=lambda kv: kv[1])
            try:
                with open(errfile, errors="replace") as ef:
                    tail = ef.read()[-400:]
            except OSError:
                tail = ""
            invalid.append({"launch": i, "reason": "; ".join(problems), "marks_us": dict(ev), "stderr_tail": tail})
            continue
        gap = (tr["epoch_ns"] - spawned) / 1e6
        absent = [k for k in marks if k not in tr["events"]]
        if absent:
            invalid.append({"launch": i, "reason": f"phase mark(s) missing from the trace: {', '.join(absent)}"})
            continue
        if sock and not published:
            invalid.append({"launch": i, "reason": "socket publication was not observed"})
            continue
        target = cold if i < ctx["warmup"] else cols
        if cpu_ms is not None:
            target.setdefault("window_cpu_ms", []).append(cpu_ms)
        for k in tr["events"].keys() & set(cols) - {"daemon_socket_published"}:
            target[k].append(gap + tr["events"][k] / 1e3)
        if sock:
            target["daemon_socket_published"].append((published[0] - spawned) / 1e6)
        if i >= ctx["warmup"] and idle:
            n = sum(1 for t in tr["present_us"] if t0 <= tr["epoch_ns"] + t * 1000 <= t1)
            dt = (t1 - t0) / 1e9
            idle_rows["redraws"].append(n / dt)
            idle_rows["cpu"].append(100.0 * (c1 - c0) / dt)
            idle_rows["rss"].append(rss)
    if not cols["first_shell_content"]:
        return {f"{label}_launch": failed("seyal-term", f"no valid sample; invalid: {invalid}")}
    o = "seyal-term window (its own trace; ends at the presentation queue, not photons)"
    rows = {f"{label}_{k}": make_row("m", "ms", o, v, warm=cold.get(k, []), note="warmup field = first launch(es) of this harness run; same state dir, so not a cold disk cache; times are from process spawn" + ("; daemon_socket_published is the socket file first seen by a 1 ms poll" if k == "daemon_socket_published" else "")) for k, v in cols.items()}
    if idle:
        rows[f"{label}_idle_redraws_per_s"] = make_row("m", "count", o, idle_rows["redraws"], note=f"{ctx['idle_s']} s after {ctx['settle_s']} s settle; includes cursor blink")
        rows[f"{label}_idle_cpu_pct"] = make_row("m", "pct", o, idle_rows["cpu"], note="one core = 100; window process only (not its shell), includes the trace writer thread")
        rows[f"{label}_rss"] = make_row("m", "mib", o, idle_rows["rss"], note="one tab, one pane, after idle")
    if invalid:
        for row in rows.values():
            row["invalid_samples"] = invalid
            row["note"] = f"INCOMPLETE: {len(invalid)} launch(es) excluded as invalid. " + row.get("note", "")
    return rows


def window_service(ctx):
    """The default, service-backed launch (`seyal-term` with no --local), one scenario per row prefix:
    absent (no daemon: the window starts one and waits for it), existing (daemon already running with its
    saved layout: a window reopen), active (existing daemon holding N extra running sessions). Phases come
    from the window's trace (service_ensure_begin, service_already_live / service_spawned / service_ready,
    remote_connected, layout_ready, first_shell_content) plus the daemon socket's first appearance seen by a
    1 ms poll. Daemon-internal phases (state load, shell spawn) are not separated here."""
    exe = os.path.join(ctx["bin"], "seyal-term")
    sock = ctx["env"]["SEYAL_SOCKET"]
    env = ctx["env"]

    def stop_daemon():
        subprocess.run([exe, "--stop-all"], env=env, capture_output=True, timeout=60)
        end = time.time() + 10
        while os.path.exists(sock) and time.time() < end:
            time.sleep(0.02)
        if os.path.exists(sock):
            raise RuntimeError("the previous daemon's socket is still present after --stop-all")

    def start_daemon():
        subprocess.Popen([exe, "--service"], env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
        end = time.time() + 20
        while time.time() < end:
            if subprocess.run([exe, "--ctl", "core.info"], env=env, capture_output=True, timeout=30).returncode == 0:
                return
            time.sleep(0.05)
        raise RuntimeError("daemon did not start")

    def add_sessions(n):
        for _ in range(n):
            r = subprocess.run([exe, "--ctl", "session.create", json.dumps({"argv": ["/bin/sh", "-c", "sleep 100000"]})], env=env, capture_output=True, timeout=30)
            if r.returncode != 0:
                raise RuntimeError("session.create failed: " + r.stderr.decode()[-200:])

    phases = ("service_ensure_begin", "remote_connected", "layout_ready")
    rows = {}
    wanted = ctx["service_scenarios"]
    unknown = set(wanted) - {"absent", "existing", "active"}
    if unknown:
        return {"window_service": failed("seyal-term", f"unknown --service-scenarios: {', '.join(sorted(unknown))}")}
    try:
        stop_daemon()
        if "absent" in wanted:
            rows.update(window_launch(ctx, "winsvc_absent", args=(), idle=False, before=lambda i: stop_daemon(), after=lambda i: stop_daemon(),
                                      sock=sock, marks=phases + ("service_spawned", "service_ready")))
        start_daemon()
        if "existing" in wanted:
            rows.update(window_launch(ctx, "winsvc_existing", args=(), idle=False, sock=None, marks=phases + ("service_already_live",)))
        if "active" in wanted:
            add_sessions(ctx["service_sessions"])
            rows.update(window_launch(ctx, f"winsvc_active{ctx['service_sessions']}", args=(), idle=False, sock=None, marks=phases + ("service_already_live",)))
    except (RuntimeError, subprocess.SubprocessError) as e:
        rows["winsvc_launch"] = failed("seyal-term", str(e))
    finally:
        try:
            stop_daemon()
        except (RuntimeError, subprocess.SubprocessError) as e:
            rows.setdefault("winsvc_cleanup", failed("seyal-term", str(e)))
    return rows


def reap(proc):
    """Waits for the window to exit (killing it after 10 s) and returns the CPU time it used in ms
    (user + system, from wait4), or None when the kernel did not report it."""
    end = time.time() + 10
    while time.time() < end:
        try:
            pid, _, ru = os.wait4(proc.pid, os.WNOHANG)
        except ChildProcessError:
            return None
        if pid:
            proc.returncode = 0
            return (ru.ru_utime + ru.ru_stime) * 1000.0
        time.sleep(0.01)
    proc.kill()
    try:
        _, _, ru = os.wait4(proc.pid, 0)
        proc.returncode = -9
        return (ru.ru_utime + ru.ru_stime) * 1000.0
    except ChildProcessError:
        return None


def unsuitable_session():
    """Why the machine cannot show a window right now (None when it can). A locked console cannot present;
    a sleeping display or covered window shows up as surface_occluded in the trace itself."""
    out = sh(["ioreg", "-r", "-k", "IOConsoleLocked", "-d", "1"])
    if '"IOConsoleLocked" = Yes' in out:
        return "console is locked"
    # A locked screen can leave IOConsoleLocked at No; the session record carries the lock.
    if '"CGSSessionScreenIsLocked"=Yes' in out.replace(" ", ""):
        return "screen is locked"
    return None


# A first draw skipped while the window is being created lasts tens of milliseconds; longer means nobody could see it.
OCCLUSION_LIMIT_US = 1_000_000


def read_trace(path):
    """Parse a trace. The last line may be cut off by the process ending (ignored); any other damage is a problem."""
    out = {"events": {}, "epoch_ns": None, "present_us": [], "problems": []}
    try:
        lines = open(path).read().split("\n")
    except OSError as e:
        out["problems"].append(f"trace unreadable: {e}")
        return out
    complete = bool(lines) and lines[-1] == ""
    if complete:
        lines.pop()
    dropped = occluded = 0
    seen = []
    for n, text in enumerate(lines):
        try:
            r = json.loads(text)
            ev, t = r["ev"], r["t_us"]
            if not isinstance(ev, str) or not isinstance(t, int):
                raise ValueError("fields")
        except (ValueError, KeyError, TypeError):
            if complete or n != len(lines) - 1:
                out["problems"].append(f"malformed trace line {n + 1}")
            continue
        if ev == "process_start":
            if out["epoch_ns"] is not None:
                out["problems"].append("two process_start lines")
            out["epoch_ns"] = r.get("epoch_ns")
        elif ev == "present":
            out["present_us"].append(t)
        elif ev == "dropped_records":
            dropped += r["count"] if isinstance(r.get("count"), int) and r["count"] > 0 else 1
        elif ev == "trace_capped":
            out["problems"].append("trace reached its size cap")
        elif ev in ("surface_occluded", "window_occluded", "window_unoccluded"):
            seen.append((ev, t))
        out["events"].setdefault(ev, t)
    # A brief occlusion while the window is being created is normal (a skipped first draw, then
    # window_unoccluded, then content). One that is never resolved, or that happens once there is
    # content on screen, is a window nobody could see.
    first = out["events"].get("first_shell_content")
    if seen and seen[-1][0] != "window_unoccluded":
        occluded += 1
    # A window that waited for the screen (locked, display asleep, covered) is not a start-up time.
    if seen and seen[-1][0] == "window_unoccluded" and seen[-1][1] - seen[0][1] > OCCLUSION_LIMIT_US:
        occluded += 1
    occluded += sum(1 for ev, t in seen if ev != "window_unoccluded" and first is not None and t > first)
    if out["epoch_ns"] is None:
        out["problems"].append("no process_start")
    if dropped:
        out["problems"].append(f"{dropped} trace record(s) dropped")
    if occluded:
        out["problems"].append(f"window was occluded ({occluded} occlusion event(s)): display asleep, other Space or window covered")
    return out


def cpu_seconds(pid):
    return parse_cpu_seconds(sh(["ps", "-o", "cputime=", "-p", str(pid)]))


def parse_cpu_seconds(value):
    """Cumulative process CPU from ps, with optional days, hours and fractional seconds."""
    fields = re.fullmatch(r"(?:(?:(\d{1,9})-)?(\d{1,9}):)?(\d{1,9}):(\d{1,2}(?:\.\d+)?)", value.strip())
    if fields is None:
        return None
    days, hours, minutes, seconds = fields.groups()
    if (days and int(hours) >= 24) or (hours and int(minutes) >= 60) or float(seconds) >= 60:
        return None
    return int(days or 0) * 86400 + int(hours or 0) * 3600 + int(minutes) * 60 + float(seconds)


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


LATENCY_SCHEMA = "seyal-latency/1"


def latency_ingest(ctx):
    """Row `input_to_visible_latency` from a `seyal-latency-bench run` result.json. The headline numbers are the
    helper's raw capture times (floor not subtracted); the floor-adjusted view rides along as extra fields. Nothing
    is invented: a missing, unreadable, foreign-schema, invalid or wrongly-attributed file gives a failed row (never
    a number), and no file gives no row here (cmd_run then records the unsupported/not-run row). The result must
    name the SHA-256 of the binary it measured, and it must equal that of the binary this run reports (and the
    commit, when the helper was told one)."""
    path = ctx.get("latency_result")
    owner = "seyal-latency-bench (external window capture; raw, floor reported separately)"
    if not path:
        return {}
    name = "input_to_visible_latency"
    fail = lambda why: {name: failed(owner, why)}
    try:
        with open(path) as f:
            doc = json.load(f)
    except (OSError, ValueError) as e:
        return fail(f"{path}: unreadable: {e}")
    # A run with an output-load pane measures something else: it gets its own row, so it is never
    # compared with (or filed as) the quiet-window latency.
    loaded = doc.get("parameters", {}).get("output_load") if isinstance(doc, dict) and isinstance(doc.get("parameters"), dict) else None
    if isinstance(loaded, dict) and loaded.get("enabled") is True:
        name = LATENCY_UNDER_OUTPUT
    if not isinstance(doc, dict) or doc.get("schema") != LATENCY_SCHEMA:
        return fail(f"{path}: not a {LATENCY_SCHEMA} result")
    if doc.get("status") != "ok":
        return fail("helper reported invalid: " + "; ".join(map(str, doc.get("problems") or ["no reason given"])))
    ms = doc.get("latency_ms")
    floor = doc.get("floor_ms")
    ok_num = lambda v: isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)
    if not isinstance(ms, list) or not ms or not all(ok_num(v) and v >= 0 for v in ms) or not ok_num(floor):
        return fail(f"{path}: latency_ms or floor_ms missing or not numeric")
    params = doc.get("parameters") if isinstance(doc.get("parameters"), dict) else {}
    measured = params.get("seyal_sha256")
    exe = os.path.join(ctx["bin"], "seyal-term") if ctx.get("bin") else None
    try:
        import hashlib
        have = hashlib.sha256(open(exe, "rb").read()).hexdigest() if exe else None
    except OSError:
        have = None
    if not isinstance(measured, str) or not have:
        return fail(f"{path}: cannot attribute the result to a binary (result hash {measured!r}, local {exe})")
    if measured.lower() != have:
        return fail(f"{path}: measured binary {measured[:12]} is not the binary of this run ({have[:12]})")
    claimed = params.get("seyal_commit")
    tree_commit = ctx.get("commit")
    if claimed and tree_commit and not tree_commit.startswith(str(claimed).lower()):
        return fail(f"{path}: result was taken for commit {str(claimed)[:12]}, this run is {tree_commit[:12]}")
    calib = doc.get("calibration") if isinstance(doc.get("calibration"), dict) else {}
    row = make_row(name, "ms", owner, ms,
                   note=f"key post to first captured frame that shows the glyph, raw (floor {floor:.2f} ms measured separately, calibration n={calib.get('n')}; floor_adjusted_stats is the derived view); slow trials counted at their lower bound; capture timestamps, not photons")
    row["floor_ms"] = floor
    row["floor_adjusted_stats"] = doc.get("floor_adjusted_stats")
    row["calibration"] = {k: calib.get(k) for k in ("n", "stats")}
    row["machine"] = doc.get("machine")
    row["parameters"] = params
    row["seyal_trace"] = doc.get("seyal_trace")
    row["censored_trials"] = doc.get("censored_trials") or []
    invalid = [x for x in (doc.get("invalid_trials") or []) if isinstance(x, dict)]
    if invalid:
        row["invalid_samples"] = invalid
        row["note"] = f"INCOMPLETE: {len(invalid)} trial(s) excluded as invalid. " + row["note"]
    hz = (doc.get("machine") or {}).get("refresh_hz") if isinstance(doc.get("machine"), dict) else None
    if ok_num(hz):
        ctx["refresh_hz"] = hz
    return {name: row}


WORKLOADS = {"latency": latency_ingest, "pty": pty_flood, "startup": service_startup, "service": service_ipc_and_scale, "gpu": term_bench, "window": window_launch, "window_service": window_service, "synthetic": synthetic}


def clean_env(priv):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("SEYAL_", "XDG_"))}
    env.update(HOME=priv + "/h", XDG_RUNTIME_DIR=priv, XDG_STATE_HOME=priv + "/st", SEYAL_STATE_DIR=priv + "/st", SEYAL_SOCKET=priv + "/core.sock")
    return env


def fixture_identity(bytes_, a):
    """Everything that changes what a row measures; two results compare only when this matches."""
    return f"pty_bytes={bytes_};panes={a.panes};samples={a.samples};warmup={a.warmup};idle_s={a.idle_seconds:g};settle_s={a.settle_seconds:g};service_sessions={a.service_sessions};scenarios={a.service_scenarios}"


def cmd_run(a):
    tree = os.path.abspath(a.tree)
    bytes_ = FIXTURE_BYTES if a.full_fixture else a.pty_bytes
    only = a.only.split(",") if a.only else ["pty", "startup", "service", "gpu"]
    priv = tempfile.mkdtemp(prefix="sph.")
    os.chmod(priv, 0o700)
    env = clean_env(priv)
    os.makedirs(env["HOME"]); os.makedirs(env["SEYAL_STATE_DIR"])
    ctx = {"bin": os.path.abspath(a.bin_dir) if a.bin_dir else os.path.join(tree, "target", "release"), "env": env, "samples": a.samples, "warmup": a.warmup, "pty_bytes": bytes_,
           "panes": [int(x) for x in a.panes.split(",")], "slowdown": a.inject_slowdown, "gpu": None, "idle_s": a.idle_seconds, "settle_s": a.settle_seconds, "service_sessions": a.service_sessions, "service_scenarios": a.service_scenarios.split(","), "latency_result": a.latency_result, "commit": sh(["git", "-C", tree, "rev-parse", "HEAD"])}
    fixture = fixture_identity(bytes_, a)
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
    if ctx.get("refresh_hz"):
        meta["refresh_hz"] = ctx["refresh_hz"]
    meta["pty_fixture_bytes_full"] = FIXTURE_BYTES
    try:  # the binaries actually measured (--bin-dir builds share the tree's commit)
        import hashlib
        meta["seyal_term_sha256"] = hashlib.sha256(open(os.path.join(ctx["bin"], "seyal-term"), "rb").read()).hexdigest()[:16]
        meta["bin_dir"] = ctx["bin"]
    except OSError:
        pass
    meta["pane_scale_platform_limit"] = "50 shell panes created through seyalctl; documented limit = whatever session.create accepts"
    doc = {"meta": meta, "workloads": results}
    out = a.out or os.path.join(tree, "target", "perf", f"harness-{meta['commit'][:12]}-{time.strftime('%Y%m%dT%H%M%S')}.json")
    os.makedirs(os.path.dirname(out) or ".", exist_ok=True)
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
        incomplete = (len(b.get("invalid_samples", [])), len(c.get("invalid_samples", [])))
        rows.append({"metric": name, "unit": b["unit"], "base_p50": b["p50"], "cand_p50": c["p50"], "diff": diff, "pct": pct, "verdict": verdict, "inside_baseline_spread": inside,
                     "noisy": noisy, "base_cv_pct": b["cv_pct"], "cand_cv_pct": c["cv_pct"], "n": (b["n"], c["n"]), "direction": "worse" if worse > 0 else "better", "invalid_launches": incomplete})
    return rows, mism


def render_compare(rows, mism, threshold):
    out = [f"# Comparison (investigation threshold {threshold:g}%, report only)"]
    if mism:
        out += ["", "NOT MATCHED, no comparison made:"] + [f"- {m}" for m in mism]
        return "\n".join(out)
    out += ["", "| metric | unit | base p50 | cand p50 | diff | % | n | noise (cv%) | verdict |", "|---|---|---|---|---|---|---|---|---|"]
    for r in rows:
        if r.get("verdict", "").startswith("not comparable") and "(unsupported/unsupported)" in r.get("verdict", "") + " (" + r.get("reason", "") + ")":
            continue  # a metric neither side measures is not a result
        if "unit" not in r:
            out.append(f"| {r['metric']} | | | | | | | | {r['verdict']}{' (' + r['reason'] + ')' if r.get('reason') else ''} |")
        else:
            out.append(f"| {r['metric']} | {r['unit']} | {r['base_p50']:.2f} | {r['cand_p50']:.2f} | {r['diff']:+.2f} | {r['pct']:+.1f} | {r['n'][0]}/{r['n'][1]} | "
                       f"{r['base_cv_pct']:.1f}/{r['cand_cv_pct']:.1f}{' noisy' if r['noisy'] else ''} | {r['verdict']} ({r['direction']}){' (inside baseline spread; rerun)' if r['inside_baseline_spread'] else ''}{' INCOMPLETE: invalid launches excluded ' + str(r['invalid_launches']) if any(r['invalid_launches']) else ''} |")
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


# ---- A/B: the standing qualification of a change against its base ------------------------------
def merge_runs(docs):
    """One result from several rounds on the same tree: samples and warm-ups are concatenated, invalid launches
    are unioned, and a round in which a row failed is kept as an invalid entry (the good rounds still count, but
    the row is marked INCOMPLETE, never silently averaged)."""
    out = {"meta": dict(docs[0]["meta"]), "workloads": {}}
    ok, other, failures = {}, {}, {}
    for d in docs:
        for name, row in d["workloads"].items():
            if row["status"] == "ok":
                have = ok.setdefault(name, {**row, "samples": [], "warmup": [], "invalid_samples": []})
                have["samples"] += row["samples"]
                have["warmup"] += row.get("warmup", [])
                have["invalid_samples"] += row.get("invalid_samples", [])
            elif row["status"] == "failed":
                failures.setdefault(name, []).append(row.get("reason", "failed"))
                other.setdefault(name, row)
            else:
                other.setdefault(name, row)
    for name, row in other.items():
        if name not in ok:
            out["workloads"][name] = row
    for name, row in ok.items():
        # A failed workload has its own row name (e.g. window_launch), so a failure in any round marks every row.
        extra = [{"round_failed": f"{fname}: {reason}"} for fname, reasons in failures.items() for reason in reasons]
        merged = make_row(name, row["unit"], row["owner"], row["samples"], warm=row["warmup"], note=row.get("note"))
        invalid = row["invalid_samples"] + extra
        if invalid:
            merged["invalid_samples"] = invalid
            merged["note"] = "INCOMPLETE: invalid launches or failed rounds excluded. " + (merged.get("note") or "")
        out["workloads"][name] = merged
    return out


def cmd_ab(a):
    """Run base and candidate trees interleaved (the order alternates each round so machine drift hits both),
    merge the rounds and compare. Report only: the 10% investigation trigger is not a gate."""
    import shlex
    trees = {"base": os.path.abspath(a.base), "cand": os.path.abspath(a.cand)}
    for name, t in trees.items():
        if not os.path.exists(os.path.join(t, "target", "release", "seyal-term")):
            sys.exit(f"{name}: {t}/target/release/seyal-term is not built (build both trees with the same toolchain, locked, release)")
    out = os.path.abspath(a.out or os.path.join(trees["cand"], "target", "perf", f"ab-{time.strftime('%Y%m%dT%H%M%S')}"))
    os.makedirs(out, exist_ok=True)
    runs = {"base": [], "cand": []}
    load = []
    for r in range(a.rounds):
        for name in (("base", "cand") if r % 2 == 0 else ("cand", "base")):
            f = os.path.join(out, f"{name}.{r}.json")
            if os.path.exists(f):  # a reused --out must not pass an older round off as this one
                os.unlink(f)
            load.append(round(os.getloadavg()[0], 1))
            cmd = [sys.executable, "-I", os.path.abspath(__file__), "run", "--tree", trees[name], "--only", a.only, "--samples", str(a.samples),
                   "--warmup", str(a.warmup), "--out", f, *shlex.split(a.run_args)]
            p = subprocess.run(cmd, capture_output=True, text=True)
            if not os.path.exists(f):
                sys.exit(f"{name} round {r} produced no result:\n{p.stdout[-600:]}\n{p.stderr[-600:]}")
            runs[name].append(json.load(open(f)))
    docs = {n: merge_runs(d) for n, d in runs.items()}
    if not any(r["status"] == "ok" for d in docs.values() for r in d["workloads"].values()):
        sys.exit("no workload produced a result in any round; raw: " + out)
    for n, d in docs.items():
        d["meta"]["rounds"] = a.rounds
        d["meta"]["load_1m_before_each_run"] = load
        with open(os.path.join(out, f"{n}.json"), "w") as f:
            json.dump(d, f, indent=1)
    rows, mism = compare(docs["base"], docs["cand"], a.threshold)
    report = render_compare(rows, mism, a.threshold)
    report += f"\n\nrounds={a.rounds} samples/round={a.samples} workloads={a.only} load(1m) before each run: {load}\nbase={docs['base']['meta']['commit'][:12]} cand={docs['cand']['meta']['commit'][:12]}\nraw: {out}"
    with open(os.path.join(out, "report.md"), "w") as f:
        f.write(report + "\n")
    print(report)
    return 3 if mism else (1 if a.fail_on_regression and any(x["verdict"] == "investigate" for x in rows) else 0)


# ---- self-test (deterministic) ----------------------------------------------------------------
def selftest():
    fails = []
    def check(cond, what):
        if not cond:
            fails.append(what)
    for raw, seconds in [(" 0:12.25", 12.25), ("75:00", 4500), ("1:03:02.5", 3782.5),
                         ("2-04:03:02", 187382), ("", None), ("00:NaN", None), ("12:60", None),
                         ("1-24:00:00", None), ("1-01:30", None), ("1:60:00", None)]:
        check(parse_cpu_seconds(raw) == seconds, f"cumulative time {raw!r}")
    check(FIXTURE_BYTES == 200_000_000 and FIXTURE_BYTES != 200 * 1024 * 1024, "fixture is 200 MB decimal")
    s = list(range(1, 101))
    check((percentile(s, 50), percentile(s, 95), percentile(s, 99)) == (50, 95, 99), "nearest-rank percentiles")
    check(percentile([7], 99) == 7 and percentile([], 50) is None, "percentile edge cases")
    # scripted clock: each work() call takes exactly the scripted duration
    seq = iter([0.0, 0.5, 0.5, 0.6, 0.6, 0.9, 0.9, 1.0])
    warm, out = measure(lambda: None, 3, 1, clock=lambda: next(seq))
    check(len(warm) == 1 and len(out) == 3 and abs(warm[0] - 500) < 1e-9, "warm-up kept apart from samples")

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
    # A/B merging: rounds concatenate, invalid launches are kept, a failed round is not averaged away
    r1, r2 = doc([10.0, 11.0]), doc([12.0, 13.0])
    r2["workloads"]["lat"]["invalid_samples"] = [{"launch": 0, "reason": "occluded"}]
    m = merge_runs([r1, r2])["workloads"]["lat"]
    check(m["n"] == 4 and m["p50"] == 11.0 and m["invalid_samples"] and "INCOMPLETE" in m["note"], "A/B rounds merge, invalid launches stay visible")
    r3 = doc([1.0]); r3["workloads"]["lat"] = failed("p", "stalled")
    for order in ([r1, r3], [r3, r1]):
        mm = merge_runs(order)["workloads"]["lat"]
        check(mm["status"] == "ok" and mm["n"] == 2 and mm["invalid_samples"] == [{"round_failed": "lat: stalled"}], "a failed round neither erases the good ones nor goes unmarked")
    r4 = doc([5.0]); r4["workloads"]["window_launch"] = failed("p", "stalled")
    check(merge_runs([r1, r4])["workloads"]["lat"]["invalid_samples"] == [{"round_failed": "window_launch: stalled"}], "a failure under another row name still marks the good rows")
    check(merge_runs([r3, r3])["workloads"]["lat"]["status"] == "failed", "all rounds failed stays failed")
    # trace integrity: damaged or compromised traces are reported, never silently counted
    import tempfile
    def trace_of(*lines, tail=""):
        f = tempfile.NamedTemporaryFile("w", suffix=".jsonl", delete=False)
        f.write("\n".join(lines) + "\n" + tail); f.close()
        try:
            return read_trace(f.name)
        finally:
            os.unlink(f.name)
    ps = '{"t_us":0,"ev":"process_start","epoch_ns":5,"pid":1}'
    ok = trace_of(ps, '{"t_us":9,"ev":"first_shell_content"}', '{"t_us":10,"ev":"present","draw_us":1}')
    check(not ok["problems"] and ok["events"]["first_shell_content"] == 9 and ok["present_us"] == [10], "clean trace parses")
    check(not trace_of(ps, '{"t_us":9,"ev":"present"}', tail='{"t_us":10,"ev":"pres')["problems"], "a cut-off last line is tolerated")
    check(any("malformed" in p for p in trace_of(ps, "not json", '{"t_us":9,"ev":"present"}')["problems"]), "a malformed middle line is a problem")
    check(any("cap" in p for p in trace_of(ps, '{"t_us":9,"ev":"trace_capped"}')["problems"]), "trace_capped is a problem")
    check(any("dropped" in p for p in trace_of(ps, '{"t_us":9,"ev":"dropped_records","count":3}')["problems"]), "dropped records are a problem")
    check(any("occluded" in p for p in trace_of(ps, '{"t_us":9,"ev":"surface_occluded"}')["problems"]), "an occluded surface is a problem")
    check(any("occluded" in p for p in trace_of(ps, '{"t_us":9,"ev":"window_occluded"}')["problems"]), "ending occluded is a problem")
    check(not trace_of(ps, '{"t_us":2,"ev":"surface_occluded"}', '{"t_us":3,"ev":"window_unoccluded"}', '{"t_us":9,"ev":"first_shell_content"}')["problems"], "a skipped first draw resolved by window_unoccluded is tolerated")
    check(any("occluded" in p for p in trace_of(ps, '{"t_us":2,"ev":"surface_occluded"}', '{"t_us":9,"ev":"first_shell_content"}')["problems"]), "an unresolved skipped draw is a problem")
    check(not trace_of(ps, '{"t_us":2,"ev":"window_occluded"}', '{"t_us":3,"ev":"window_unoccluded"}', '{"t_us":9,"ev":"first_shell_content"}')["problems"], "a brief occlusion while the window is created is tolerated")
    check(any("occluded" in p for p in trace_of(ps, '{"t_us":2,"ev":"surface_occluded"}', '{"t_us":7000000,"ev":"window_unoccluded"}', '{"t_us":7001000,"ev":"first_shell_content"}')["problems"]), "a skipped first draw that lasted seconds is a problem, not a start-up time")
    check(any("occluded" in p for p in trace_of(ps, '{"t_us":5,"ev":"first_shell_content"}', '{"t_us":9,"ev":"window_occluded"}', '{"t_us":12,"ev":"window_unoccluded"}')["problems"]), "occlusion after first content is a problem")
    check(any("process_start" in p for p in trace_of('{"t_us":9,"ev":"present"}')["problems"]), "a trace without process_start is a problem")
    check(any("malformed" in p for p in trace_of(ps, '{"ev":"trace_capped"}', '{"t_us":9,"ev":"present"}')["problems"]), "an event without t_us is malformed, not a crash")
    inv = doc(noise(100)); inv["workloads"]["lat"]["invalid_samples"] = [{"launch": 1, "reason": "x"}]
    check("INCOMPLETE" in render_compare(*compare(base, inv), 10.0), "invalid launches are shown in a comparison")
    check(lat(base, inv)["invalid_launches"] == (0, 1), "invalid launches are counted per side in the comparison row")
    ns = argparse.Namespace(panes="1", samples=5, warmup=1, idle_seconds=8.0, settle_seconds=3.0, service_sessions=4, service_scenarios="absent")
    f0 = fixture_identity(1, ns)
    check(fixture_identity(1, argparse.Namespace(**{**vars(ns), "idle_seconds": 4.0})) != f0, "idle duration is part of the fixture identity")
    check(fixture_identity(1, argparse.Namespace(**{**vars(ns), "settle_seconds": 1.0})) != f0, "settle duration is part of the fixture identity")
    check(any("malformed" in p for p in trace_of(ps, '{"t_us":9,"ev":"present"}', "garbage")["problems"]), "a complete but unparsable last line is a problem")
    check(any("dropped" in p for p in trace_of(ps, '{"t_us":9,"ev":"dropped_records","count":"x"}')["problems"]), "a bad drop count still counts as dropped, not a crash")
    # input_to_visible_latency ingestion: real numbers only from a valid helper file about this very binary
    import hashlib
    import tempfile as _tf
    bindir = _tf.mkdtemp()
    with open(os.path.join(bindir, "seyal-term"), "wb") as bf:
        bf.write(b"fake seyal binary")
    sha = hashlib.sha256(b"fake seyal binary").hexdigest()
    def latency_file(params=None, **over):
        d = {"schema": LATENCY_SCHEMA, "status": "ok", "unit": "ms", "floor_ms": 8.0, "latency_ms": [10.0, 12.0, 11.0, 30.0],
             "floor_adjusted_stats": {"p50": 3.0}, "calibration": {"n": 40, "stats": {"p50": 8.0}}, "machine": {"cpu": "c", "refresh_hz": 120.0},
             "invalid_trials": [{"trial": 3, "reason": "a frame changed before the stimulus was posted"}], "censored_trials": [{"trial": 1, "at_least_ms": 700.0}],
             "parameters": {"seed": 1, "seyal_sha256": sha, **(params or {})}, "seyal_trace": None}
        d.update(over)
        f = _tf.NamedTemporaryFile("w", suffix=".json", delete=False)
        json.dump(d, f); f.close()
        return f.name
    def ingest(path, commit="a" * 40):
        c = {"latency_result": path, "bin": bindir, "commit": commit}
        return latency_ingest(c).get("input_to_visible_latency"), c
    def c_names(path):
        return sorted(latency_ingest({"latency_result": path, "bin": bindir, "commit": "a" * 40}))
    def ingest_named(path, key):
        return latency_ingest({"latency_result": path, "bin": bindir, "commit": "a" * 40}).get(key)
    good, c = ingest(latency_file())
    check(good and good["status"] == "ok" and good["unit"] == "ms" and good["n"] == 4 and good["p50"] == 11.0 and good["p99"] == 30.0, "latency result becomes an ms row with percentiles of the RAW times")
    loaded_row = ingest_named(latency_file(params={"output_load": {"enabled": True, "program": "/usr/bin/awk"}}), LATENCY_UNDER_OUTPUT)
    check(loaded_row and loaded_row["status"] == "ok" and loaded_row["parameters"]["output_load"]["enabled"] is True, "a result taken under output load is filed as its own row")
    check(c_names(latency_file(params={"output_load": {"enabled": True}})) == [LATENCY_UNDER_OUTPUT], "an output-load result never fills the quiet-window row")
    check(c_names(latency_file(params={"output_load": {"enabled": False}})) == ["input_to_visible_latency"] and c_names(latency_file()) == ["input_to_visible_latency"], "a result without output load keeps the quiet-window row")
    check(c_names(latency_file(params={"output_load": {"enabled": True}}, status="invalid", problems=["x"])) == [LATENCY_UNDER_OUTPUT], "a failed output-load result fails its own row, not the quiet-window one")
    check(good["floor_ms"] == 8.0 and good["floor_adjusted_stats"]["p50"] == 3.0 and good["calibration"]["n"] == 40 and good["machine"]["cpu"] == "c" and c["refresh_hz"] == 120.0, "floor, adjusted view, calibration and machine metadata are carried apart from the headline")
    check(good["invalid_samples"][0]["reason"].startswith("a frame changed") and good["censored_trials"][0]["at_least_ms"] == 700.0 and "INCOMPLETE" in good["note"], "invalid and censored trials are listed")
    check(latency_ingest({"latency_result": None}) == {} and latency_ingest({}) == {}, "no file: no row from the ingester")
    check(UNSUPPORTED["input_to_visible_latency"].startswith("not run"), "absent file leaves a not-run row")
    for label, over in (("invalid helper status", {"status": "invalid", "problems": ["x"]}), ("missing floor", {"floor_ms": None}), ("empty latencies", {"latency_ms": []}),
                        ("negative latency", {"latency_ms": [-1.0]}), ("wrong schema", {"schema": "other/1"}), ("non-numeric", {"latency_ms": ["a"]})):
        row, _ = ingest(latency_file(**over))
        check(row and row["status"] == "failed", f"{label} gives a failed row, not a number")
    check(ingest("/nonexistent/latency.json")[0]["status"] == "failed", "an unreadable file fails the row")
    other = ingest(latency_file(params={"seyal_sha256": "b" * 64}))[0]
    check(other["status"] == "failed" and "not the binary of this run" in other["reason"], "a result about a different binary is refused")
    nohash = ingest(latency_file(params={"seyal_sha256": None}))[0]
    check(nohash["status"] == "failed" and "cannot attribute" in nohash["reason"], "a result without a binary hash is refused")
    wrongcommit = ingest(latency_file(params={"seyal_commit": "deadbee"}))[0]
    check(wrongcommit["status"] == "failed" and "commit" in wrongcommit["reason"], "a result for another commit is refused")
    check(ingest(latency_file(params={"seyal_commit": "aaaaaaa"}))[0]["status"] == "ok", "a matching commit prefix is accepted")
    check("refresh_hz" in MATCH_KEYS, "refresh rate must match for results to compare")
    lb, lc = doc([1.0]), doc([1.0])
    lb["workloads"]["input_to_visible_latency"], lc["workloads"]["input_to_visible_latency"] = good, ingest(latency_file(latency_ms=[x * 1.5 for x in [10.0, 12.0, 11.0, 30.0]]))[0]
    cmp_rows = compare(lb, lc)[0]
    check(any(r["metric"] == "input_to_visible_latency" and r["verdict"] == "investigate" for r in cmp_rows), "compare ingests latency rows (raw times) and flags a 50% slowdown")
    os.unlink(os.path.join(bindir, "seyal-term")); os.rmdir(bindir)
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
    r.add_argument("--bin-dir", help="directory holding the binaries to run instead of <tree>/target/release (variant builds)")
    r.add_argument("--out"); r.add_argument("--samples", type=int, default=5); r.add_argument("--warmup", type=int, default=1)
    r.add_argument("--pty-bytes", type=int, default=QUICK_BYTES); r.add_argument("--full-fixture", action="store_true", help="exactly 200,000,000 bytes (milestone close)")
    r.add_argument("--panes", default=",".join(map(str, PANE_SCALE))); r.add_argument("--only", help="comma list of: " + ",".join(WORKLOADS))
    r.add_argument("--idle-seconds", type=float, default=8.0, help="idle window length for the window workload")
    r.add_argument("--service-scenarios", default="absent,existing,active", help="window_service scenarios to run: absent, existing, active")
    r.add_argument("--service-sessions", type=int, default=4, help="extra running sessions in the window_service active scenario")
    r.add_argument("--settle-seconds", type=float, default=3.0, help="wait after first content before idle sampling (window workload)")
    r.add_argument("--latency-result", help="result.json written by seyal-latency-bench; ingested by `--only latency` as input_to_visible_latency")
    r.add_argument("--inject-slowdown", type=float, default=0.0, help="percent extra work in the synthetic workload (harness validation)")
    ab = sub.add_parser("ab", help="interleaved base-vs-candidate measurement of two built trees (the UI-change gate)")
    ab.add_argument("--base", required=True); ab.add_argument("--cand", required=True)
    ab.add_argument("--only", default="window", help="workloads, comma list (window, window_service, ...)")
    ab.add_argument("--rounds", type=int, default=4); ab.add_argument("--samples", type=int, default=6); ab.add_argument("--warmup", type=int, default=1)
    ab.add_argument("--run-args", default="", help="extra arguments for each `run`, e.g. '--idle-seconds 4'")
    ab.add_argument("--threshold", type=float, default=10.0); ab.add_argument("--out")
    ab.add_argument("--fail-on-regression", action="store_true", help="exit 1 on 'investigate' (off by default: report only)")
    c = sub.add_parser("compare"); c.add_argument("base"); c.add_argument("cand"); c.add_argument("--threshold", type=float, default=10.0)
    c.add_argument("--fail-on-regression", action="store_true", help="exit 1 on 'investigate' (off by default: report only)")
    rp = sub.add_parser("report"); rp.add_argument("result")
    sub.add_parser("selftest")
    a = p.parse_args()
    if a.cmd == "run":
        return cmd_run(a)
    if a.cmd == "ab":
        return cmd_ab(a)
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
