#!/usr/bin/env python3
"""Session recorder for coding agents (docs/design/agent-recording.md).

  python3 -I scripts/agent-recorder.py plan     [--agent K ...] [--scenario S ...] [--seyal-bin DIR]
  python3 -I scripts/agent-recorder.py run      [--agent K ...] [--scenario S ...] [--out DIR]
                                                [--seyal-bin DIR] [--install-hooks] [--yes]
  python3 -I scripts/agent-recorder.py acp --agent K --manifest FILE --scenario tasks|resume|decline
                                            [--seyal-bin DIR] --yes
  python3 -I scripts/agent-recorder.py mask     RUN_DIR|recording.jsonl [--out DIR] [--mask-regex RE ...]
  python3 -I scripts/agent-recorder.py validate FILE...
  python3 -I scripts/agent-recorder.py selftest          (pure: no daemon, no network, no agent)

Records, per scenario and agent, hook events, screen states, process state and timing, in order,
into one JSON Lines file written by a single writer that assigns `seq`. Agent differences are data
(scripts/agent-recorder/agents/*.json); scenarios are data (scripts/agent-recorder/scenarios/*.json).
This file contains no agent names. Recordings stay on this computer, outside any git checkout.
Live runs send synthetic prompts to the selected provider. Recordings stay local.
"""
import argparse, base64, contextlib, datetime, getpass, io, json, os, platform, re, shutil, signal, socket, subprocess, sys, tempfile, threading, time

HERE = os.path.dirname(os.path.abspath(__file__))
DATA = os.path.join(HERE, "agent-recorder")
FORMAT = 1
SOURCES = ("hook", "screen", "process", "input", "daemon", "marker")
RESULTS = ("completed", "aborted", "blocked")
VERBS = ("start", "wait_ready", "marker", "prompt", "paste", "keys", "queue_reply", "wait_state", "wait_text",
         "wait_quiet", "answer", "pause_for_person", "close", "probe")
FIELD_LISTS = ("ready_text", "idle_text", "working_text", "approval_text", "login_text", "pause_for_person_text")
PLAN_STATEMENT = """\
This uses YOUR OWN installed and signed-in agent CLIs and YOUR OWN subscription/account for each.
It makes real model calls that count against your usage limits.
It sends nothing to Seyal or to anyone else (no telemetry). Recordings are written only to a local
folder outside any git checkout, and a masked copy is made only when you run `mask`.
Environment values and tokens are never recorded.
The agents themselves still write their usual history, session and trust state in your real home directory
(for example the agent's own config folder); the recorder does not isolate or remove that."""
SPOOL_MAX = 65536


class Blocked(Exception):
    """The scenario cannot run here; it is recorded as blocked, never as passed."""


class Aborted(Exception):
    pass


class Interrupted(Exception):
    """Ctrl-C / SIGTERM reached a scenario; the whole run stops (never just that scenario)."""

    def __init__(self, result="aborted", why="interrupted by person"):
        super().__init__(why)
        self.result, self.why = result, why


def now_iso(t=None):
    return datetime.datetime.fromtimestamp(time.time() if t is None else t, datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"


# ---------------------------------------------------------------- data

def load_json(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def load_agents(root=DATA):
    d = os.path.join(root, "agents")
    return {a["kind"]: a for a in (load_json(os.path.join(d, n)) for n in sorted(os.listdir(d)) if n.endswith(".json"))}


def load_scenarios(root=DATA):
    d = os.path.join(root, "scenarios")
    return {s["id"]: s for s in (load_json(os.path.join(d, n)) for n in sorted(os.listdir(d)) if n.endswith(".json"))}


def validate_agent(a):
    errs = []
    for k in ("kind", "binary", "start"):
        if not isinstance(a.get(k), (str, dict)) or not a.get(k):
            errs.append(f"agent: missing {k}")
    if not (isinstance(a.get("version_cmd"), list) and a["version_cmd"]):
        errs.append(f"agent {a.get('kind')}: version_cmd must be a non-empty list")
    for f in FIELD_LISTS:
        v = a.get(f)
        if not isinstance(v, list) or not all(isinstance(x, str) for x in v):
            errs.append(f"agent {a.get('kind')}: {f} must be a list of regexes")
            continue
        for rx in v:
            try:
                re.compile(rx)
            except re.error as e:
                errs.append(f"agent {a.get('kind')}: bad regex in {f}: {e}")
    for f in ("escape_keys", "interrupt_keys"):
        if not (isinstance(a.get(f), list) and a[f]):
            errs.append(f"agent {a.get('kind')}: {f} must be a non-empty list")
    if not isinstance(a.get("settle_secs"), (int, float)):
        errs.append(f"agent {a.get('kind')}: settle_secs must be a number")
    if not isinstance(a.get("timeouts"), dict):
        errs.append(f"agent {a.get('kind')}: timeouts must be an object")
    if not isinstance(a.get("prompts"), dict) or not a.get("prompts"):
        errs.append(f"agent {a.get('kind')}: prompts must be an object")
    return errs


def validate_scenario(s, agents):
    errs = []
    if not s.get("id") or not isinstance(s.get("steps"), list) or not s["steps"]:
        return [f"scenario {s.get('id')}: needs id and steps"]
    for i, st in enumerate(s["steps"]):
        v = st.get("verb")
        where = f"scenario {s['id']} step {i}"
        if v not in VERBS:
            errs.append(f"{where}: unknown verb {v!r}")
            continue
        for a in agents.values():
            for key in ("prompt",):
                if key in st and st[key] not in a.get("prompts", {}):
                    errs.append(f"{where}: agent {a['kind']} has no prompt {st[key]!r}")
            if "field" in st and st["field"] not in FIELD_LISTS:
                errs.append(f"{where}: unknown field {st['field']!r}")
            if "keys_from" in st and not isinstance(a.get(st["keys_from"]), list):
                errs.append(f"{where}: agent {a['kind']} has no {st['keys_from']!r}")
        if v in ("prompt", "paste", "queue_reply") and "prompt" not in st:
            errs.append(f"{where}: needs prompt")
        if v == "keys" and not ("keys" in st or "keys_from" in st):
            errs.append(f"{where}: needs keys or keys_from")
        if v == "wait_text" and not ("field" in st or "regex" in st):
            errs.append(f"{where}: needs field or regex")
        if v == "answer" and st.get("choice") not in ("approve", "deny"):
            errs.append(f"{where}: choice must be approve or deny")
        if v == "probe" and not st.get("action"):
            errs.append(f"{where}: needs action")
        w = st.get("when")
        if w is not None and not (isinstance(w, dict) and ({"text", "not_text"} & set(w))):
            errs.append(f"{where}: when needs text or not_text")
    return errs


def validate_data(agents, scenarios):
    errs = []
    for a in agents.values():
        errs += validate_agent(a)
    for s in scenarios.values():
        errs += validate_scenario(s, agents)
    return errs


# ---------------------------------------------------------------- recording format

def validate_recording(lines):
    """Errors in the lines (strings) of one recording; [] when it is well formed."""
    errs = []
    rows = []
    for n, line in enumerate(lines, 1):
        if not line.strip():
            continue
        try:
            rows.append((n, json.loads(line)))
        except ValueError as e:
            errs.append(f"line {n}: not JSON ({e})")
    if errs:
        return errs
    if len(rows) < 2:
        return ["needs a header and a footer"]
    n0, h = rows[0]
    if h.get("type") != "header":
        errs.append(f"line {n0}: first line must be the header")
    else:
        if h.get("format") != FORMAT:
            errs.append(f"header: format must be {FORMAT}")
        for k, t in (("synthetic", bool), ("label", str), ("masked", bool), ("scenario", str), ("started_wall", str)):
            if not isinstance(h.get(k), t):
                errs.append(f"header: {k} must be {t.__name__}")
        ag = h.get("agent")
        if not (isinstance(ag, dict) and isinstance(ag.get("kind"), str) and isinstance(ag.get("version"), str)):
            errs.append("header: agent needs kind and version strings")
        ho = h.get("host")
        if not (isinstance(ho, dict) and isinstance(ho.get("os"), str) and isinstance(ho.get("arch"), str)):
            errs.append("header: host needs os and arch strings")
        if not (isinstance(h.get("seyal"), dict) and isinstance(h["seyal"].get("commit"), str)):
            errs.append("header: seyal.commit must be a string")
        if h.get("synthetic") is True and not str(h.get("label", "")).startswith("SYNTHETIC"):
            errs.append('header: a synthetic recording needs a label starting with "SYNTHETIC"')
        if h.get("synthetic") is False and str(h.get("label", "")).startswith("SYNTHETIC"):
            errs.append("header: a label starting with SYNTHETIC on a non-synthetic recording")
    nl, f = rows[-1]
    if f.get("type") != "footer":
        errs.append(f"line {nl}: last line must be the footer")
    else:
        if f.get("result") not in RESULTS:
            errs.append(f"footer: result must be one of {RESULTS}")
        if not (isinstance(f.get("notes"), list) and all(isinstance(x, str) for x in f["notes"])):
            errs.append("footer: notes must be a list of strings")
        if not isinstance(f.get("ended_wall"), str):
            errs.append("footer: ended_wall must be a string")
        if f.get("events") != len(rows) - 2:
            errs.append(f"footer: events says {f.get('events')} but there are {len(rows) - 2}")
    last_seq, last_mono = 0, 0
    for n, e in rows[1:-1]:
        if e.get("type") != "event":
            errs.append(f"line {n}: expected an event")
            continue
        if not (isinstance(e.get("seq"), int) and e["seq"] == last_seq + 1):
            errs.append(f"line {n}: seq must be {last_seq + 1}")
        last_seq = e["seq"] if isinstance(e.get("seq"), int) else last_seq
        m = e.get("mono_ms")
        if not (isinstance(m, int) and m >= last_mono):
            errs.append(f"line {n}: mono_ms must be an int >= {last_mono}")
        else:
            last_mono = m
        if not isinstance(e.get("wall"), str):
            errs.append(f"line {n}: wall must be a string")
        if e.get("source") not in SOURCES:
            errs.append(f"line {n}: source must be one of {SOURCES}")
        if not (isinstance(e.get("name"), str) and e["name"]):
            errs.append(f"line {n}: name must be a non-empty string")
        d = e.get("data")
        if not isinstance(d, dict):
            errs.append(f"line {n}: data must be an object")
            continue
        s = e.get("source")
        if s == "screen" and not (isinstance(d.get("text"), str) and isinstance(d.get("generation"), int) and isinstance(d.get("session"), str)):
            errs.append(f"line {n}: screen data needs session, generation, text")
        if s == "hook" and not isinstance(d.get("argv"), list):
            errs.append(f"line {n}: hook data needs argv")
        if s == "process" and not isinstance(d.get("running"), bool):
            errs.append(f"line {n}: process data needs running")
        if s == "marker" and not isinstance(d.get("step"), str):
            errs.append(f"line {n}: marker data needs step")
    return errs


class Recording:
    """The single writer: every source calls `emit`, which assigns `seq` under one lock."""

    def __init__(self, path, header):
        self.path = path
        self.lock = threading.Lock()
        self.seq = 0
        self.last_mono = 0
        self.t0 = time.monotonic()
        self.t0_wall = time.time()
        self.f = open(path, "w", encoding="utf-8")
        self.f.write(json.dumps(dict(header, type="header", started_wall=now_iso(self.t0_wall))) + "\n")
        self.f.flush()

    def emit(self, source, name, data, at_wall=None):
        with self.lock:
            true_ms = int(((at_wall if at_wall is not None else time.time()) - self.t0_wall) * 1000)
            if source == "hook" and at_wall is not None:
                # mono_ms stays monotone (arrival order); the shim's true time is kept beside it
                data = dict(data, shim_ms=true_ms, shim_wall=now_iso(at_wall))
            mono = max(true_ms, self.last_mono, 0)
            self.last_mono = mono
            self.seq += 1
            row = {"type": "event", "seq": self.seq, "mono_ms": mono, "wall": now_iso(self.t0_wall + mono / 1000), "source": source, "name": name, "data": data}
            self.f.write(json.dumps(row, ensure_ascii=False) + "\n")
            self.f.flush()
            return self.seq

    def close(self, result, notes):
        with self.lock:
            self.f.write(json.dumps({"type": "footer", "events": self.seq, "ended_wall": now_iso(), "result": result, "notes": notes}) + "\n")
            self.f.close()


def make_header(scenario, kind, version, commit, synthetic=False, label=""):
    return {"format": FORMAT, "synthetic": synthetic, "label": label, "masked": False, "agent": {"kind": kind, "version": version},
            "scenario": scenario, "host": {"os": platform.system(), "arch": platform.machine()}, "seyal": {"commit": commit}}


def redact_secrets(v):
    """Values under keys that name a token or secret are never recorded."""
    if isinstance(v, dict):
        return {k: ("<redacted>" if re.search(r"token|secret|password|api_?key", k, re.I) and x is not None else redact_secrets(x)) for k, x in v.items()}
    if isinstance(v, list):
        return [redact_secrets(x) for x in v]
    return v


# ---------------------------------------------------------------- hook shim and spool

def shim_main(args):
    """`_shim SPOOL REAL SOCK ARGV...`: append argv and stdin (never the environment) to the spool as
    one O_APPEND line, then run the real client against the isolated socket with the same stdin."""
    spool, real, sock, argv = args[0], args[1], args[2], args[3:]
    data = b"" if sys.stdin.isatty() else sys.stdin.buffer.read()
    rec = {"t_ms": int(time.time() * 1000), "argv": argv, "stdin": data[:SPOOL_MAX].decode("utf-8", "replace"), "truncated": len(data) > SPOOL_MAX}
    try:
        fd = os.open(spool, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o600)
        try:
            os.write(fd, (json.dumps(rec) + "\n").encode())
        finally:
            os.close(fd)
    except OSError:
        pass
    env = dict(os.environ, SEYAL_SOCKET=sock)
    try:
        return subprocess.run([real] + argv, input=data, env=env).returncode
    except OSError:
        return 127


def write_shim(path, spool, real, sock):
    script = os.path.abspath(__file__)
    q = lambda s: "'" + s.replace("'", "'\\''") + "'"
    with open(path, "w") as f:
        f.write(f"#!/bin/sh\nexec python3 -I {q(script)} _shim {q(spool)} {q(real)} {q(sock)} \"$@\"\n")
    os.chmod(path, 0o700)


class SpoolReader:
    def __init__(self, path):
        self.path = path
        self.offset = os.path.getsize(path) if os.path.exists(path) else 0

    def read_new(self):
        out = []
        try:
            with open(self.path, "rb") as f:
                f.seek(self.offset)
                buf = f.read()
        except OSError:
            return out
        end = buf.rfind(b"\n") + 1
        self.offset += end
        for line in buf[:end].splitlines():
            try:
                rec = json.loads(line)
            except ValueError:
                continue
            argv = rec.get("argv") or []
            stdin = rec.get("stdin", "")
            try:
                stdin = json.loads(stdin)
            except ValueError:
                pass
            # argv is kept verbatim (replay runs it as is). The event name: `agent hook K EVENT` names
            # it; `agent report STATE` does not, so the payload's hook_event_name, else the state word.
            if argv[:2] == ["agent", "hook"] and len(argv) > 3:
                name = argv[3]
            elif argv[:2] == ["agent", "report"] and len(argv) > 2:
                hen = stdin.get("hook_event_name") if isinstance(stdin, dict) else None
                name = hen if isinstance(hen, str) and hen else argv[2]
            else:
                name = "cli:" + " ".join(argv[:2])
            out.append((rec.get("t_ms", 0) / 1000.0, name, {"argv": argv, "stdin": redact_secrets(stdin), **({"truncated": True} if rec.get("truncated") else {})}))
        return out


# ---------------------------------------------------------------- masking

class Masker:
    """Stable placeholders: the same input gives the same placeholder within one Masker (one run)."""

    def __init__(self, repo_paths=(), extra=(), strings=()):
        self.map, self.counts = {}, {}
        self.strings = sorted({x for x in strings if x and len(x) >= 3}, key=len, reverse=True)
        self.repo_paths = sorted({p for p in repo_paths if p}, key=len, reverse=True)
        home = os.path.expanduser("~")
        self.home = home if home not in ("", "/") else None
        user = getpass.getuser()
        self.user = user if len(user) >= 3 else None
        host = socket.gethostname()
        self.hosts = sorted({h for h in (host, host.split(".")[0]) if len(h) >= 3}, key=len, reverse=True)
        self.extra = [re.compile(x) for x in extra]
        tok = r"[A-Za-z0-9._~+/=-]"
        self.rules = [  # (category, regex, replacement builder); applied in this order
            ("jwt", re.compile(r"\beyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]*"), None),
            ("bearer", re.compile(r"(?i)(\bBearer\s+)" + tok + r"{8,}"), 1),
            ("seyal_secret", re.compile(r"(\bSEYAL_[A-Z0-9_]*(?:TOKEN|SECRET|KEY|PASS)[A-Z0-9_]*\s*[=:]\s*)[^\s\"',}]+"), 1),
            ("seyal_secret", re.compile(r"(\bTOK=)[^\s\"',}]+"), 1),
            ("api_key", re.compile(r"\b(?:sk|pk|rk)-[A-Za-z0-9_-]{8,}|\b(?:sk|pk|rk)_(?:live|test)_[A-Za-z0-9]{8,}|\bgh[pousr]_[A-Za-z0-9]{8,}|\bgithub_pat_[A-Za-z0-9_]{8,}|\bglpat-[A-Za-z0-9_-]{8,}|\bxox[abprs]-[A-Za-z0-9-]{8,}|\b(?:AKIA|ASIA)[A-Z0-9]{12,}|\bAIza[A-Za-z0-9_-]{20,}"), None),
            ("secret_assign", re.compile(r"(?i)([A-Za-z0-9_.-]*(?:password|passwd|secret|token|api_?key|apikey|auth)[A-Za-z0-9_.-]*[\"']?\s*[=:]\s*[\"']?)(?![<\s])[^\s\"',}]{3,}"), 1),
            ("email", re.compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+"), None),
            ("uuid", re.compile(r"\b[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\b"), None),
            ("ipv4", re.compile(r"\b(?:\d{1,3}\.){3}\d{1,3}\b"), None),
            ("hex", re.compile(r"\b[0-9a-fA-F]{32,}\b"), None),
            ("longtoken", re.compile(r"(?<![A-Za-z0-9+/_=-])(?=[A-Za-z0-9+/_-]*\d)(?=[A-Za-z0-9+/_-]*[A-Za-z])[A-Za-z0-9+/_-]{32,}={0,2}(?![A-Za-z0-9+/_=-])"), None),
        ]

    def ph(self, cat, value):
        key = (cat, value)
        if key not in self.map:
            n = 1 + sum(1 for c, _ in self.map if c == cat)
            self.map[key] = f"<{cat}-{n}>"
        self.counts[cat] = self.counts.get(cat, 0) + 1
        return self.map[key]

    def fixed(self, s, needle, repl, cat, word=False):
        if not needle or needle not in s:
            return s
        pat = re.compile((r"(?<![A-Za-z0-9_])" + re.escape(needle) + r"(?![A-Za-z0-9_])") if word else re.escape(needle))
        s, n = pat.subn(lambda _m: repl, s)
        if n:
            self.counts[cat] = self.counts.get(cat, 0) + n
        return s

    def text(self, s):
        for p in self.repo_paths:
            s = self.fixed(s, p, "<repo>", "repo_path")
        if self.home:
            s = self.fixed(s, self.home, "~", "home")
        for cat, rx, keep in self.rules:
            if keep:
                s = rx.sub(lambda m, c=cat: m.group(1) + self.ph(c, m.group(0)[len(m.group(1)):]), s)
            else:
                s = rx.sub(lambda m, c=cat: self.ph(c, m.group(0)), s)
        s = self.wrapped(s)
        for h in self.hosts:
            s = self.fixed(s, h, "<host>", "hostname", word=True)
        s = re.sub(r"\b[\w-]+\.(?:local|lan|home|internal)\b", lambda m: self.ph("hostname", m.group(0)), s)
        s = re.sub(r"(?<![\w/])(/(?:Users|home)/)(?!Shared\b|Guest\b|<)([^/\s\"'<>:]+)", lambda m: m.group(1) + self.ph("otheruser", m.group(2)), s)
        if self.user:
            s = self.fixed(s, self.user, "<user>", "username", word=True)
        for x in self.strings:
            s = self.fixed(s, x, "<name>", "name", word=True)
        for rx in self.extra:
            s = rx.sub(lambda m: self.ph("custom", m.group(0)), s)
        return s

    WRAP = re.compile(r"(?<![A-Za-z0-9+/_=.-])[A-Za-z0-9+/_=-]{4,}(?:[ \t]*\n[ \t]*[A-Za-z0-9+/_=-]{4,})+(?![A-Za-z0-9+/_=.-])")

    def wrapped(self, s):
        """A secret split by a screen line wrap: judge the run with newlines and indent removed."""
        def one(m):
            joined = re.sub(r"\s+", "", m.group(0))
            if len(joined) >= 20 and re.search(r"\d", joined) and re.search(r"[A-Za-z]", joined):
                return self.ph("wrapped_secret", joined)
            return m.group(0)
        return self.WRAP.sub(one, s)

    def value(self, v):
        if isinstance(v, str):
            return self.text(v)
        if isinstance(v, list):
            return [self.value(x) for x in v]
        if isinstance(v, dict):
            return {k: (self.ph("secret_field", x) if isinstance(x, str) and x and re.search(r"token|secret|passw|api_?key|auth", k, re.I) and not x.startswith("<") else self.value(x)) for k, x in v.items()}
        return v


def recordings_under(path):
    if os.path.isfile(path):
        return [path]
    found = []
    for root, _dirs, files in os.walk(path):
        found += [os.path.join(root, f) for f in files if f == "recording.jsonl"]
    return sorted(found)


def git_user_name():
    """The git display name, read at mask time ('' when unset or git is missing)."""
    try:
        r = subprocess.run(["git", "config", "user.name"], capture_output=True, text=True, timeout=10, cwd=tempfile.gettempdir(), stdin=subprocess.DEVNULL)
        return r.stdout.strip()
    except (OSError, subprocess.TimeoutExpired):
        return ""


def review_text(e):
    """The hook payload or input text of an event, as lines for REVIEW.md (masked already)."""
    d = e.get("data") or {}
    if e.get("source") == "hook":
        parts = [" ".join(str(x) for x in d.get("argv") or [])]
        sin = d.get("stdin")
        parts += (json.dumps(sin, ensure_ascii=False) if not isinstance(sin, str) else sin).splitlines()
        return parts
    if isinstance(d.get("text"), str):
        return d["text"].splitlines()
    return [json.dumps({k: v for k, v in d.items()}, ensure_ascii=False)]


def mask_recordings(paths, out=None, extra=(), base=None, strings=(), use_git_name=True):
    """Write recording.masked.jsonl for each recording and REVIEW.md; the originals are untouched."""
    if out:
        check_out_dir(out)
    repos = []
    for p in paths:  # the temp repo path of each run is in its header-adjacent notes
        try:
            with open(p, encoding="utf-8") as f:
                for line in f:
                    e = json.loads(line)
                    if e.get("type") == "footer":
                        repos += [n.split("=", 1)[1] for n in e.get("notes", []) if n.startswith("repo=")]
        except (OSError, ValueError):
            pass
    names = list(strings) + ([git_user_name()] if use_git_name else [])
    m = Masker(repos, extra, names)
    review = ["# Review before sharing", "",
              "Masked copies only: the originals stay on this computer and were not changed. Masking is pattern based and cannot catch every secret,",
              "so read the screen snapshots below (and the masked files) before sharing anything. Nothing here was uploaded.", ""]
    outs = []
    for p in paths:
        dest_dir = out if out else os.path.dirname(p)
        os.makedirs(dest_dir, exist_ok=True)
        dest = os.path.join(dest_dir, "recording.masked.jsonl") if not out else os.path.join(out, os.path.relpath(os.path.dirname(p), base or os.path.dirname(p)), "recording.masked.jsonl")
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        before = dict(m.counts)
        snaps, texts = [], []
        with open(p, encoding="utf-8") as src, open(dest, "w", encoding="utf-8") as dst:
            for line in src:
                if not line.strip():
                    continue
                e = json.loads(line)
                e = m.value(e)
                if e.get("type") == "header":
                    e["masked"] = True
                if e.get("type") == "event" and e.get("source") == "screen":
                    snaps.append(e)
                elif e.get("type") == "event" and e.get("source") in ("hook", "input"):
                    texts.append(e)
                dst.write(json.dumps(e, ensure_ascii=False) + "\n")
        errs = validate_recording(open(dest, encoding="utf-8").read().splitlines())
        if errs:
            raise RuntimeError(f"masked file is not a valid recording: {errs[:3]}")
        counts = {k: v - before.get(k, 0) for k, v in m.counts.items() if v - before.get(k, 0)}
        review.append(f"## {os.path.relpath(p, base) if base else p}")
        review.append("")
        review.append("Redactions: " + (", ".join(f"{k}={v}" for k, v in sorted(counts.items())) or "none"))
        review.append("")
        review.append(f"Screen snapshots that changed ({len(snaps)}); first lines of each, masked:")
        for e in snaps:
            lines = [l.rstrip() for l in e["data"]["text"].splitlines() if l.strip()][:5]
            review.append(f"- seq {e['seq']} (+{e['mono_ms']} ms)")
            review += ["      " + l[:140] for l in lines]
        review.append("")
        review.append(f"Hook payload and input text ({len(texts)} events; first 5 lines each, masked" + ("; first 100 shown" if len(texts) > 100 else "") + "):")
        for e in texts[:100]:
            review.append(f"- seq {e['seq']} {e['source']} {e['name']}")
            review += ["      " + l[:140] for l in [x.rstrip() for x in review_text(e) if x.strip()][:5]]
        review.append("")
        outs.append(dest)
    rpath = os.path.join(out if out else (os.path.dirname(paths[0]) if len(paths) == 1 else os.path.commonpath([os.path.dirname(p) for p in paths])), "REVIEW.md")
    os.makedirs(os.path.dirname(rpath), exist_ok=True)
    with open(rpath, "w", encoding="utf-8") as f:
        f.write("\n".join(review) + "\n")
    return outs, rpath


# ---------------------------------------------------------------- environment checks

def in_git_tree(path):
    p = os.path.realpath(path)
    while True:
        if os.path.exists(os.path.join(p, ".git")):
            return p
        parent = os.path.dirname(p)
        if parent == p:
            return None
        p = parent


def default_out():
    if platform.system() == "Darwin":
        return os.path.expanduser("~/Library/Application Support/seyal-recordings")
    return os.path.join(os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share"), "seyal-recordings")


def check_out_dir(path):
    """Refuse an output folder inside any git work tree (recordings must never reach a repository)."""
    top = in_git_tree(path)
    if top:
        raise Aborted(f"refusing --out {path}: inside the git work tree {top}; recordings stay outside every checkout")


def agent_version(a):
    exe = shutil.which(a["version_cmd"][0])
    if not exe:
        return None, None
    try:
        r = subprocess.run([exe] + a["version_cmd"][1:], capture_output=True, text=True, timeout=15, stdin=subprocess.DEVNULL)
        line = (r.stdout or r.stderr).strip().splitlines()
        return exe, (line[0] if line else "unknown")
    except (OSError, subprocess.TimeoutExpired):
        return exe, "unknown"


def hooks_present(a, home=None):
    if a.get("hooks_preinstalled"):
        return True
    p = os.path.join(home or os.path.expanduser("~"), *a.get("hooks_settings", ["-"]))
    try:
        with open(p, encoding="utf-8") as f:
            return "# seyal-hook" in f.read()
    except OSError:
        return False


def git_commit():
    root = os.path.dirname(HERE)
    try:
        return subprocess.run(["git", "-C", root, "rev-parse", "HEAD"], capture_output=True, text=True, timeout=10).stdout.strip() or "unknown"
    except (OSError, subprocess.TimeoutExpired):
        return "unknown"


def select(args, agents, scenarios):
    kinds = args.agent or [k for k, a in agents.items() if a.get("default")]
    for k in kinds:
        if k not in agents:
            raise Aborted(f"unknown agent {k!r}; known: {', '.join(sorted(agents))}")
    ids = args.scenario or list(scenarios)
    for s in ids:
        if s not in scenarios:
            raise Aborted(f"unknown scenario {s!r}; known: {', '.join(scenarios)}")
    return kinds, ids


# ---------------------------------------------------------------- daemon

class Daemon:
    """The seyald this run started, in a private short-path directory. Stops only itself."""

    def __init__(self, bin_dir):
        self.bin = bin_dir
        base = tempfile.gettempdir()
        if len(base) > 60:
            base = "/tmp"
        self.dir = tempfile.mkdtemp(prefix="sr-", dir=base)  # 0700; short: unix socket paths are limited (~104)
        self.sock = os.path.join(self.dir, "core.sock")
        self.spool = os.path.join(self.dir, "hooks.spool")
        self.shim = os.path.join(self.dir, "seyalctl-shim")
        self.proc = None
        self.event_after = 0  # daemon events already seen; a later scenario never replays an earlier one's

    def env(self):
        env = {k: v for k, v in os.environ.items() if not k.startswith("SEYAL_")}
        env.update(SEYAL_SOCKET=self.sock, SEYAL_CONFIG=os.path.join(self.dir, "config.toml"), SEYAL_CLI=self.shim)
        return env

    def start(self):
        open(os.path.join(self.dir, "config.toml"), "w").close()
        open(self.spool, "w").close()
        os.chmod(self.spool, 0o600)
        write_shim(self.shim, self.spool, os.path.join(self.bin, "seyalctl"), self.sock)
        self.proc = subprocess.Popen([os.path.join(self.bin, "seyald"), self.sock], stdout=open(os.path.join(self.dir, "daemon.log"), "w"), stderr=subprocess.STDOUT, env=self.env(), stdin=subprocess.DEVNULL)
        t = time.monotonic()
        while subprocess.run([os.path.join(self.bin, "seyald"), "--status", self.sock], capture_output=True, env=self.env()).returncode != 0:
            if self.proc.poll() is not None or time.monotonic() - t > 30:
                raise Aborted("seyald did not become ready (see daemon.log in " + self.dir + ")")
            time.sleep(0.1)

    def ctl(self, action, args=None, timeout=60):
        """(exit code, parsed JSON or text). Exit codes: 0 ok, 1 action error, 2 usage, 3 unreachable, 4 denied, 5 not found."""
        try:
            r = subprocess.run([os.path.join(self.bin, "seyalctl"), "--json", action, json.dumps(args or {})], capture_output=True, text=True, env=self.env(), timeout=timeout, stdin=subprocess.DEVNULL)
        except subprocess.TimeoutExpired:
            return 124, {"error": "timeout"}
        out = (r.stdout or r.stderr).strip()
        try:
            return r.returncode, json.loads(out) if out else None
        except ValueError:
            return r.returncode, out

    def stop(self):
        if self.proc is None:
            return
        subprocess.run([os.path.join(self.bin, "seyald"), "--stop", self.sock], capture_output=True, env=self.env())
        try:
            self.proc.wait(15)
        except subprocess.TimeoutExpired:
            self.proc.terminate()
            try:
                self.proc.wait(10)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()

    def remove(self):
        shutil.rmtree(self.dir, ignore_errors=True)  # exactly the directory this run created


def make_repo():
    repo = os.path.realpath(tempfile.mkdtemp(prefix="seyal-rec-repo-"))
    with open(os.path.join(repo, "README.md"), "w") as f:
        f.write("# Throwaway repository\n\nCreated by the Seyal session recorder; safe to delete.\n")
    with open(os.path.join(repo, "notes.txt"), "w") as f:
        f.write("one\ntwo\nthree\n")
    git = ["git", "-C", repo, "-c", "user.name=recorder", "-c", "user.email=recorder@invalid.example", "-c", "commit.gpgsign=false"]
    for c in (["init", "-q"], ["add", "."], ["commit", "-q", "-m", "initial"]):
        subprocess.run(git + c, check=True, capture_output=True, stdin=subprocess.DEVNULL)
    return repo


# ---------------------------------------------------------------- scenario interpreter

class Runner:
    def __init__(self, daemon, agent, scenario, rec, repo, name, interactive):
        self.d, self.a, self.sc, self.rec, self.repo, self.name, self.interactive = daemon, agent, scenario, rec, repo, name, interactive
        self.session = None
        self.screen = ""
        self.generation = -1
        self.stop = threading.Event()
        self.threads = []
        self.reader = SpoolReader(daemon.spool)
        self.notes = []
        self.closed = False

    # -- data helpers
    def seconds(self, v, default=60):
        if isinstance(v, (int, float)):
            return float(v)
        if v == "settle":
            return float(self.a["settle_secs"])
        return float(self.a["timeouts"].get(v, default)) if isinstance(v, str) else float(default)

    def matches(self, field_or_list):
        pats = self.a[field_or_list] if isinstance(field_or_list, str) and field_or_list in FIELD_LISTS else [field_or_list]
        return any(re.search(p, self.screen, re.M) for p in pats)

    def subst(self, v):
        if isinstance(v, str):
            return v.replace("{name}", self.name).replace("{repo}", self.repo).replace("{recorder_dir}", DATA)
        if isinstance(v, list):
            return [self.subst(x) for x in v]
        if isinstance(v, dict):
            return {k: self.subst(x) for k, x in v.items()}
        return v

    # -- sources
    def pump_screen(self):
        gen = -1
        last = None
        while not self.stop.is_set():
            self.d.ctl("session.wait", {"session": self.session, "after": gen, "timeout_ms": 1000}, timeout=15)
            rc, r = self.d.ctl("session.read", {"session": self.session}, timeout=15)
            if rc != 0 or not isinstance(r, dict) or "text" not in r:
                time.sleep(0.5)
                continue
            gen = r.get("generation", gen)
            if r["text"] != last:
                last = r["text"]
                self.screen, self.generation = last, gen
                self.rec.emit("screen", "snapshot", {"session": self.session, "generation": gen, "text": last, "cursor": r.get("cursor") or [0, 0]})

    def pump_process(self):
        last = None
        while not self.stop.is_set():
            rc, r = self.d.ctl("session.foreground", {"session": self.session}, timeout=15)
            if rc == 0 and isinstance(r, dict):
                cur = {"running": bool(r.get("running")), "name": r.get("name") or "", "pids": [p for p in (r.get("pids") or []) if isinstance(p, int)]}
                if cur != last:
                    last = cur
                    self.rec.emit("process", "foreground", cur)
            rc, g = self.d.ctl("agent.get", {"agent": self.name}, timeout=15)
            if rc == 0 and isinstance(g, dict):
                tree = {"running": not (g.get("process") or {}).get("exited", False), "name": g.get("kind", ""), "pids": []}
                if tree != getattr(self, "_tree", None):
                    self._tree = tree
                    self.rec.emit("process", "tree", tree)
            self.stop.wait(1.0)

    def pump_daemon(self):
        while not self.stop.is_set():
            after = self.d.event_after
            rc, r = self.d.ctl("events.poll", {"after": after, "timeout_ms": 1000, "limit": 100}, timeout=15)
            if rc == 0 and isinstance(r, dict):
                for ev in r.get("events", []):
                    after = max(after, ev.get("seq", after))
                    self.d.event_after = after
                    data = redact_secrets(ev.get("data") if isinstance(ev.get("data"), dict) else {"value": ev.get("data")})
                    self.rec.emit("daemon", str(ev.get("kind", "event")), dict(data, daemon_seq=ev.get("seq")))
                after = max(after, r.get("last_seq", after))
                self.d.event_after = after
            else:
                time.sleep(0.5)

    def pump_spool(self):
        while not self.stop.is_set():
            for t, name, data in self.reader.read_new():
                self.rec.emit("hook", name, data, at_wall=t)
            self.stop.wait(0.05)

    def begin(self):
        tmpl = self.subst(self.a["start"])
        if tmpl.get("cwd"):
            # agent.start does not apply `cwd` to a fresh isolated service (the agent would start in the
            # person's home folder), so start it through a wrapper that enters the throwaway repository
            # first and refuses to run anywhere else.
            inner = tmpl.get("argv") or [shutil.which(self.a["binary"]) or self.a["binary"], *self.a.get("launch_args", [])]
            tmpl["argv"] = ["/bin/sh", "-c", 'cd "$1" || exit 97; shift; exec "$@"', "sh", tmpl["cwd"], *inner]
        rc, r = self.d.ctl("agent.start", tmpl, timeout=60)
        if rc != 0 or not isinstance(r, dict):
            raise Blocked(f"agent.start failed (exit {rc}): {str(r)[:200]}")
        self.session = r.get("session") or (r.get("agent_info") or {}).get("session")
        if not self.session:
            rc, g = self.d.ctl("agent.get", {"agent": self.name})
            self.session = g.get("session") if isinstance(g, dict) else None
        if not self.session:
            raise Blocked("agent.start returned no session")
        self.reader = SpoolReader(self.d.spool)  # hooks from here on belong to this scenario
        for fn in (self.pump_spool, self.pump_screen, self.pump_process, self.pump_daemon):
            t = threading.Thread(target=fn, daemon=True)
            t.start()
            self.threads.append(t)

    def finish(self):
        self.stop.set()
        for t in self.threads:
            t.join(timeout=20)
        for t, name, data in self.reader.read_new():
            self.rec.emit("hook", name, data, at_wall=t)

    # -- verbs
    def when_ok(self, st):
        w = st.get("when")
        if not w:
            return True
        if "text" in w and not self.matches(w["text"]):
            return False
        if "not_text" in w and self.matches(w["not_text"]):
            return False
        return True

    def keys_of(self, st):
        return list(st["keys"]) if "keys" in st else list(self.a[st["keys_from"]])

    def wait_for(self, cond, timeout, every=0.25):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if cond():
                return True
            time.sleep(every)
        return cond()

    def pause(self, why):
        shown = f"\n=== {self.name}: paused for you ({why}) ===\n{self.screen.rstrip()}\n"
        sys.stderr.write(shown)
        sys.stderr.write(self.a.get("pause_hint", "Type the key names you would press (e.g. `Enter`), `done` when finished, `abort` to stop this scenario.") + "\n")
        sys.stderr.write("Keys go to the agent's pane exactly as typed; the recorder answers nothing for you. `done` resumes, `abort` stops.\n")
        self.rec.emit("marker", "step", {"step": f"paused for person: {why}", "scenario_step": -1})
        if self.a.get("_answer_first_run"):
            # Opt-in (--answer-first-run): the person authorised answering the agent's known first-run
            # dialogs (folder trust for the throwaway repository, hook review) from agent data.
            self._first_run_count = getattr(self, "_first_run_count", 0)
            for rule in self.a.get("first_run_answers", []):
                if self._first_run_count < 6 and re.search(rule["text"], self.screen):
                    self._first_run_count += 1
                    self.d.ctl("agent.keys", {"agent": self.name, "keys": rule["keys"], "force": True})
                    self.rec.emit("input", "keys", {"keys": rule["keys"], "by": "recorder (--answer-first-run)", "dialog": rule["text"]})
                    time.sleep(1.5)
                    return
        if not self.interactive:
            raise Blocked(f"needs a person ({why}) but no terminal is attached")
        while True:
            sys.stderr.write("keys> ")
            sys.stderr.flush()
            line = sys.stdin.readline()
            if not line or line.strip() == "abort":
                raise Aborted("person aborted at a pause")
            if line.strip() == "done":
                return
            keys = line.split()
            if keys:
                self.d.ctl("agent.keys", {"agent": self.name, "keys": keys, "force": True})
                self.rec.emit("input", "keys", {"keys": keys, "by": "person"})
                time.sleep(1.0)
                if not self.matches("pause_for_person_text"):
                    return

    def run_step(self, i, st):
        verb = st["verb"]
        if not self.when_ok(st):
            self.rec.emit("marker", "step", {"step": f"{verb} skipped (condition not met)", "scenario_step": i})
            return
        if verb != "start":
            detail = str(st.get("label") or st.get("prompt") or st.get("field") or st.get("action") or st.get("choice") or st.get("keys_from") or "")
            self.rec.emit("marker", "step", {"step": verb + (": " + detail if detail else ""), "scenario_step": i})
        if verb == "start":
            self.begin()
            self.rec.emit("marker", "step", {"step": "start", "scenario_step": i})
        elif verb == "marker":
            pass
        elif verb == "wait_ready":
            end = time.monotonic() + self.seconds(st.get("timeout", "ready"))
            while time.monotonic() < end:
                if self.matches("login_text"):
                    raise Blocked("not signed in (a login screen is showing)")
                if self.matches("pause_for_person_text"):
                    self.pause("first-run dialog")
                    continue
                if self.matches("ready_text"):
                    # A banner can show before a first-run dialog renders: settle, then look again.
                    time.sleep(3.0)
                    if self.matches("pause_for_person_text") or self.matches("login_text"):
                        continue
                    return
                time.sleep(0.25)
            raise Blocked("agent never showed its ready screen (not installed correctly, not signed in, or patterns need updating)")
        elif verb in ("prompt", "queue_reply"):
            text = self.a["prompts"][st["prompt"]]
            action = "agent.prompt" if verb == "prompt" else "agent.queue_reply"
            self.rec.emit("input", verb, {"text": text, "prompt_id": st["prompt"]})
            rc, r = self.d.ctl(action, {"agent": self.name, "text": text, **({"force": True} if verb == "prompt" else {})})
            self.rec.emit("daemon", action + ".result", {"exit": rc, "result": redact_secrets(r)})
            if rc:
                raise Blocked(f"{action} was refused (exit {rc})")
        elif verb == "paste":
            text = self.a["prompts"][st["prompt"]]
            self.rec.emit("input", "paste", {"text": text, "prompt_id": st["prompt"]})
            rc, r = self.d.ctl("session.paste", {"session": self.session, "text": text, "confirm": True})
            self.rec.emit("daemon", "session.paste.result", {"exit": rc, "result": redact_secrets(r)})
        elif verb == "keys":
            keys = self.keys_of(st)
            self.rec.emit("input", "keys", {"keys": keys, "from": st.get("keys_from", "step")})
            rc, r = self.d.ctl("agent.keys", {"agent": self.name, "keys": keys, "force": True})
            self.rec.emit("daemon", "agent.keys.result", {"exit": rc, "result": redact_secrets(r)})
        elif verb == "wait_state":
            states = st["states"]
            cur = {}

            def ok():
                rc, g = self.d.ctl("agent.get", {"agent": self.name}, timeout=15)
                cur["s"] = g.get("state") if rc == 0 and isinstance(g, dict) else None
                return cur["s"] in states
            if not self.wait_for(ok, self.seconds(st.get("timeout", "state")), every=1.0):
                raise Blocked(f"step {i}: wait_state {states} timed out (last state {cur.get('s')})")
        elif verb == "wait_text":
            pat = st["field"] if "field" in st else st["regex"]
            if not self.wait_for(lambda: self.matches(pat), self.seconds(st.get("timeout", "turn"))):
                if not st.get("optional"):
                    raise Blocked(f"step {i}: wait_text {pat!r} timed out")
                self.notes.append(f"step {i}: {pat!r} never appeared (optional)")
        elif verb == "wait_quiet":
            secs, cap = self.seconds(st.get("secs", "settle")), self.seconds(st.get("max", 120))
            end, quiet_since, seen = time.monotonic() + cap, time.monotonic(), self.generation
            while time.monotonic() < end:
                if self.generation != seen:
                    seen, quiet_since = self.generation, time.monotonic()
                elif time.monotonic() - quiet_since >= secs:
                    return
                time.sleep(0.25)
            raise Blocked(f"step {i}: screen never went quiet for {secs}s within {cap}s")
        elif verb == "answer":
            rc, b = self.d.ctl("agent.blocked", {"agent": self.name})
            fp = b.get("fingerprint") if isinstance(b, dict) else None
            self.rec.emit("daemon", "agent.blocked", {"exit": rc, "result": redact_secrets(b)})
            if not fp:
                self.notes.append(f"step {i}: no observed approval fingerprint; nothing answered (the prompt may not be recognised by Seyal's rules)")
                return
            self.rec.emit("input", "answer", {"choice": st["choice"], "fingerprint": fp})
            rc, r = self.d.ctl("agent.answer", {"agent": self.name, "fingerprint": fp, "choice": st["choice"], "by": "recorder"})
            self.rec.emit("daemon", "agent.answer.result", {"exit": rc, "result": redact_secrets(r)})
        elif verb == "probe":
            rc, r = self.d.ctl(st["action"], {"agent": self.name})
            self.rec.emit("daemon", st["action"], {"exit": rc, "result": redact_secrets(r)})
        elif verb == "pause_for_person":
            self.pause(st.get("message", "your turn"))
        elif verb == "close":
            self.close_agent()

    def close_agent(self):
        if self.closed:
            return
        self.closed = True
        rc, r = self.d.ctl("agent.close", {"agent": self.name, "confirm": True})
        self.rec.emit("daemon", "agent.close.result", {"exit": rc, "result": redact_secrets(r)})
        time.sleep(1.0)

    def run(self):
        result, why, interrupted = "completed", None, False
        try:
            for i, st in enumerate(self.sc["steps"]):
                self.run_step(i, st)
        except Blocked as e:
            result, why = "blocked", str(e)
        except Aborted as e:
            result, why = "aborted", str(e)
        except KeyboardInterrupt:
            interrupted = True
            result, why = "aborted", "interrupted by person"
        finally:
            if self.session:
                try:
                    self.close_agent()
                except Exception:  # best effort; the daemon is stopped afterwards anyway
                    pass
            self.finish()
        if interrupted:
            raise Interrupted(result, why)
        return result, why


# ---------------------------------------------------------------- commands

def describe_step(st):
    extra = {k: v for k, v in st.items() if k != "verb"}
    return st["verb"] + (" " + json.dumps(extra, ensure_ascii=False) if extra else "")


def print_plan(args, agents, scenarios, kinds, ids, hook_diff=None, out=None):
    p = print
    p("PLAN: no scenario and no agent has run yet. (`<agent> --version` was run to print the versions below; nothing else.)\n")
    p(PLAN_STATEMENT + "\n")
    p("Output folder (must be outside any git checkout): " + (out or getattr(args, "out", None) or default_out()))
    p("Isolated daemon state: a new private directory under " + tempfile.gettempdir() + " (removed afterwards); your Seyal configuration is not read.")
    p("Throwaway repository: a new temporary git repository (two files, one local commit) is created and removed; agents only work inside it.")
    p("Seyal binaries: " + os.path.abspath(args.seyal_bin or os.path.join(os.path.dirname(HERE), "target", "release")) + "\n")
    for k in kinds:
        a = agents[k]
        exe, ver = agent_version(a)
        p(f"Agent {k}: " + (f"{exe}  version: {ver}" if exe else f"NOT FOUND on PATH (binary {a['binary']!r}); its scenarios will be recorded as blocked: not installed"))
        hp = hooks_present(a)
        p(f"  Seyal hooks in {os.path.join('~', *a.get('hooks_settings', []))}: " + ("present (yours: used as they are, never changed or removed by the recorder)" if hp else "absent"))
        if not hp:
            if getattr(args, "install_hooks", False):
                p("  --install-hooks: Seyal's report hooks WILL be written to that REAL file in your home directory (backed up first as *.before-seyal),")
                p("  exactly as in the dry-run diff below. The recorder removes them again at the end of the run (`hooks.uninstall`), checks that none remain,")
                p("  and prints the manual cleanup if it cannot. If it is killed hard (kill -9), remove them by hand: delete the commands ending in `# seyal-hook`.")
            else:
                p("  Without --install-hooks no hook events are recorded (screen and process only); nothing is installed.")
            d = (hook_diff or {}).get(k)
            p("  dry-run diff: " + (d if d else "not available (needs built Seyal binaries)"))
    p("")
    for s in ids:
        sc = scenarios[s]
        p(f"Scenario {s}: {sc['description']}")
        for i, st in enumerate(sc["steps"]):
            p(f"  {i:2d}. {describe_step(st)}")
        for k in kinds:
            used = sorted({st["prompt"] for st in sc["steps"] if "prompt" in st})
            for u in used:
                p(f"      [{k}] prompt {u!r} sends, literally: {json.dumps(agents[k]['prompts'][u], ensure_ascii=False)}")
        p("")
    p("Approval scenario: a raw Escape is sent first; if the request is still showing, it is answered DENY. Nothing is ever approved.")
    p("Besides the isolated Seyal state above, each agent also writes its usual history, session and trust state in your real home directory (its own config folder); the recorder does not isolate or clean that.")
    p("A first-run dialog (such as folder trust) pauses the scenario for you to answer; the recorder never answers it.")


def hook_diffs(args, kinds, agents):
    """Dry-run `hooks.install` (no confirm) in a short-lived isolated daemon; nothing is written."""
    bin_dir = resolve_bin(args)
    if not (os.path.isfile(os.path.join(bin_dir, "seyald")) and os.path.isfile(os.path.join(bin_dir, "seyalctl"))):
        return {}
    todo = [k for k in kinds if not hooks_present(agents[k])]
    if not todo:
        return {}
    d = Daemon(bin_dir)
    out = {}
    try:
        d.start()
        for k in todo:
            rc, r = d.ctl("hooks.install", {"agent": agents[k]["hooks_agent"]})
            out[k] = json.dumps(r, indent=2)[:3000] if rc == 0 else f"unavailable (exit {rc}): {str(r)[:200]}"
    except Aborted as e:
        out = {k: f"unavailable: {e}" for k in todo}
    finally:
        d.stop()
        d.remove()
    return out


def resolve_bin(args):
    return os.path.abspath(args.seyal_bin or os.path.join(os.path.dirname(HERE), "target", "release"))


def cmd_plan(args):
    agents, scenarios = load_agents(), load_scenarios()
    kinds, ids = select(args, agents, scenarios)
    print_plan(args, agents, scenarios, kinds, ids, hook_diff=hook_diffs(args, kinds, agents))
    return 0


TIMEOUT_NOTE = re.compile(r"timed out|never went quiet|never appeared")


def timeout_count(notes):
    return sum(1 for n in notes if TIMEOUT_NOTE.search(n))


@contextlib.contextmanager
def ignoring_signals():
    """Cleanup must finish even if the person presses Ctrl-C again."""
    old = {}
    try:
        for sg in (signal.SIGINT, signal.SIGTERM):
            try:
                old[sg] = signal.signal(sg, signal.SIG_IGN)
            except ValueError:  # not the main thread
                pass
        yield
    finally:
        for sg, h in old.items():
            signal.signal(sg, h)


def manual_cleanup_text(a, r2=None):
    f = (r2 or {}).get("file") if isinstance(r2, dict) else None
    f = f or os.path.join("~", *a.get("hooks_settings", ["<settings file>"]))
    return (f"MANUAL CLEANUP NEEDED for {a['kind']}: open {f} and delete every hook command that ends in `# seyal-hook` "
            f"(a copy from before the recorder touched it is next to it as {os.path.basename(f)}.before-seyal); "
            f"check with: grep -c 'seyal-hook' {f}")


def remove_installed_hooks(d, agents, attempted):
    """Uninstall, through the SAME isolated daemon that installed them (it holds the ownership record),
    only what this run installed, then verify nothing of ours remains. Returns warnings ([] = clean)."""
    warnings = []
    with ignoring_signals():
        for k in attempted:
            a = agents[k]
            try:
                rc, r = d.ctl("hooks.uninstall", {"agent": a["hooks_agent"], "confirm": True})
                rc2, r2 = d.ctl("hooks.uninstall", {"agent": a["hooks_agent"]})  # dry run = status
            except Exception as e:  # daemon gone, etc.
                rc, rc2, r, r2 = 1, 1, str(e), None
            clean = rc == 0 and rc2 == 0 and isinstance(r2, dict) and r2.get("would_change") is False and not hooks_present(a)
            print(f"hooks.uninstall {k}: exit {rc}, " + ("nothing of ours remains" if clean else "NOT CLEAN"))
            if not clean:
                warnings.append(f"WARNING: the Seyal hooks the recorder installed for {k} could not be removed or verified (exit {rc}/{rc2}). " + manual_cleanup_text(a, r2))
    for w in warnings:
        print(w, file=sys.stderr)
    return warnings


def run_matrix(d, agents, scenarios, kinds, ids, run_dir, repo, commit, args, interactive, summary, attempted, make_runner=None):
    """Run every scenario for every agent. Returns True when interrupted: nothing further is started."""
    make_runner = make_runner or Runner
    for k in kinds:
        a = agents[k]
        if args.install_hooks and not hooks_present(a):
            attempted.append(k)  # recorded before the call: an interrupted install is still cleaned up
            rc, r = d.ctl("hooks.install", {"agent": a["hooks_agent"], "confirm": True})
            print(f"hooks.install {k}: exit {rc}")
            if rc != 0 or not (isinstance(r, dict) and (r.get("applied") or not r.get("would_change", True))):
                raise Aborted(f"hooks.install for {k} failed (exit {rc}): {str(r)[:300]}; nothing was run")
        hp = hooks_present(a)
        exe, ver = agent_version(a)
        for s in ids:
            sc = scenarios[s]
            sdir = os.path.join(run_dir, f"{s}-{k}")
            os.makedirs(sdir, mode=0o700)
            rec = Recording(os.path.join(sdir, "recording.jsonl"), make_header(s, k, ver or "not installed", commit))
            notes = [f"repo={repo}"]
            interrupted = False
            if not exe:
                result, why = "blocked", "blocked: not installed"
            else:
                print(f"== {s} / {k}")
                notes.append("hooks " + ("present" if hp else "absent: no hook events were recorded; screen and process only"))
                a["_answer_first_run"] = bool(getattr(args, "answer_first_run", False))
                r = make_runner(d, a, sc, rec, repo, f"rec-{s}-{k}"[:40], interactive)
                try:
                    result, why = r.run()
                except (Interrupted, KeyboardInterrupt) as e:
                    interrupted = True
                    result, why = "aborted", getattr(e, "why", "interrupted by person")
                notes += getattr(r, "notes", [])
            if why:
                notes.append(why)
            rec.close(result, notes)
            summary.append((s, k, result, why or "", os.path.join(sdir, "recording.jsonl"), notes))
            if interrupted:
                return True
    return False


def cmd_run(args):
    agents, scenarios = load_agents(), load_scenarios()
    kinds, ids = select(args, agents, scenarios)
    out = os.path.abspath(args.out or default_out())
    check_out_dir(out)
    bin_dir = resolve_bin(args)
    diffs = hook_diffs(args, kinds, agents) if args.install_hooks else None
    print_plan(args, agents, scenarios, kinds, ids, hook_diff=diffs, out=out)
    for exe in ("seyald", "seyalctl"):
        if not os.path.isfile(os.path.join(bin_dir, exe)):
            raise Aborted(f"{exe} not found in {bin_dir}; build first (docs/design/agent-recording.md) or pass --seyal-bin")
    for k, v in (diffs or {}).items():
        if v.startswith("unavailable"):
            raise Aborted(f"cannot show the hook dry-run diff for {k} ({v}); not installing anything and not running")
    if not args.yes:
        sys.stdout.write("\nType `yes` to run exactly this: ")
        sys.stdout.flush()
        if sys.stdin.readline().strip() != "yes":
            print("not confirmed; nothing ran")
            return 1
    created = not os.path.exists(out)
    os.makedirs(out, mode=0o700, exist_ok=True)
    if created:
        os.chmod(out, 0o700)  # only a folder this run created; a pre-existing one keeps its mode
    run_id = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    run_dir = os.path.join(out, run_id)
    os.makedirs(run_dir, mode=0o700)
    os.chmod(run_dir, 0o700)
    commit = git_commit()
    interactive = sys.stdin.isatty()
    summary, attempted, warnings = [], [], []
    interrupted, error = False, None
    repo = d = None
    old_term = None
    try:
        old_term = signal.signal(signal.SIGTERM, lambda *_: (_ for _ in ()).throw(KeyboardInterrupt()))
    except ValueError:
        pass
    try:
        repo = make_repo()
        d = Daemon(bin_dir)
        d.start()
        interrupted = run_matrix(d, agents, scenarios, kinds, ids, run_dir, repo, commit, args, interactive, summary, attempted)
    except KeyboardInterrupt:
        interrupted = True
    except Aborted as e:
        error = e
    finally:
        with ignoring_signals():
            if d is not None:
                if attempted:
                    warnings = remove_installed_hooks(d, agents, attempted)  # BEFORE the state directory goes
                d.stop()
                d.remove()
            if repo:
                shutil.rmtree(repo, ignore_errors=True)
        if old_term is not None:
            signal.signal(signal.SIGTERM, old_term)
    print("\nResults (a blocked scenario is not a pass):")
    for s, k, result, why, path, notes in summary:
        n = timeout_count(notes)
        print(f"  {s:18s} {k:10s} {result}" + (f" ({n} timeout{'s' if n != 1 else ''})" if n else "") + f" {why}\n      {path}")
        for note in notes:
            if TIMEOUT_NOTE.search(note):
                print(f"      timeout: {note}")
    if interrupted:
        print("\nINTERRUPTED: the run was stopped; no further scenario or agent was started. Cleanup was done (hooks removed, daemon stopped, temp files removed).")
    print(f"\nRecordings are in {run_dir}\nNext: python3 -I scripts/agent-recorder.py mask {run_dir}   (then read REVIEW.md before sharing anything)")
    if error:
        raise error
    return run_exit_code(interrupted, warnings, summary)


def run_exit_code(interrupted, warnings, summary):
    if interrupted:
        return 130
    if warnings:
        return 3
    return 0 if summary and all(row[2] == "completed" for row in summary) else 1


def cmd_mask(args):
    paths = recordings_under(args.path)
    if not paths:
        raise Aborted("no recording.jsonl found")
    base = args.path if os.path.isdir(args.path) else os.path.dirname(args.path)
    if args.out:
        check_out_dir(os.path.abspath(args.out))
    outs, review = mask_recordings(paths, out=args.out, extra=args.mask_regex or [], base=base, strings=args.mask_string or [])
    for o in outs:
        print("wrote", o)
    print("wrote", review, "\nRead REVIEW.md and the masked files before sharing. Nothing was uploaded.")
    return 0


def cmd_validate(args):
    bad = 0
    for p in args.files:
        with open(p, encoding="utf-8") as f:
            errs = validate_recording(f.read().splitlines())
        print(("FAIL " if errs else "ok   ") + p)
        for e in errs:
            print("     " + e)
        bad += bool(errs)
    return 1 if bad else 0


# ---------------------------------------------------------------- selftest

def selftest():
    fails = []

    def check(cond, what):
        if not cond:
            fails.append(what)

    tmp = tempfile.mkdtemp(prefix="agent-recorder-selftest-")
    try:
        _selftest(tmp, check)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    if fails:
        print("selftest FAILED:\n  " + "\n  ".join(fails), file=sys.stderr)
        return 1
    print("agent-recorder selftest ok")
    return 0


def sample_recording(path, synthetic=False, label="", text="hello"):
    rec = Recording(path, make_header("short", "kind-a", "1.0", "abc", synthetic, label))
    rec.emit("marker", "step", {"step": "start", "scenario_step": 0})
    rec.emit("screen", "snapshot", {"session": "s1", "generation": 1, "text": text, "cursor": [0, 0]})
    rec.emit("hook", "Stop", {"argv": ["agent", "hook", "kind-a", "Stop"], "stdin": {"x": 1}})
    rec.close("completed", [])
    return path


def acp_checks():
    import runpy
    return runpy.run_path(os.path.join(DATA, "acp.py"))


def _selftest(tmp, check):
    acp = acp_checks()
    marker = acp["final_marker"]
    check(marker("ok-123", "ok-123") and marker("progress.ok-123", "ok-123", verified_write=True),
          "a unique final marker identifies a response")
    for text in ("yes-ok-123", "ok-123\ncontinued", "ok-123\nok-123", ""):
        check(not marker(text, "ok-123"), "ambiguous or missing ACP result rejected")
    check(not marker("ok-123\nok-123", "ok-123", verified_write=True),
          "duplicate marker in an otherwise verified result rejected")
    args = build_parser().parse_args(["acp", "--agent", "fixture", "--manifest", "absent", "--scenario", "resume"])
    try:
        acp["run"](args, sys.modules[__name__])
        check(False, "ACP requires explicit opt-in")
    except Aborted as error:
        check("--yes" in str(error), "opt-in checked before reading profile or starting provider")
    agents, scenarios = load_agents(), load_scenarios()
    errs = validate_data(agents, scenarios)
    check(not errs, f"shipped data invalid: {errs[:3]}")
    check(len(scenarios) == 7, f"expected 7 scenarios, found {sorted(scenarios)}")
    check(any(a.get("standin") for a in agents.values()), "a stand-in agent must exist")
    bad = dict(next(iter(agents.values())), ready_text=["("])
    check(validate_agent(bad), "a bad regex must be rejected")
    check(validate_scenario({"id": "x", "steps": [{"verb": "nope"}]}, agents), "an unknown verb must be rejected")
    check(validate_scenario({"id": "x", "steps": [{"verb": "prompt", "prompt": "missing-id"}]}, agents), "an unknown prompt id must be rejected")
    check(validate_scenario({"id": "x", "steps": [{"verb": "answer", "choice": "maybe"}]}, agents), "a bad answer choice must be rejected")

    # format: good and bad
    good = sample_recording(os.path.join(tmp, "good.jsonl"))
    lines = open(good).read().splitlines()
    check(validate_recording(lines) == [], f"good recording rejected: {validate_recording(lines)}")
    ev = json.loads(lines[2])
    ev["seq"] = 5
    check(validate_recording(lines[:2] + [json.dumps(ev)] + lines[3:]), "a seq gap must be rejected")
    ev = json.loads(lines[3])
    ev["mono_ms"] = 0
    lines2 = lines[:1] + [lines[1].replace('"mono_ms": ', '"mono_ms": 9')] + [json.dumps(ev)] + lines[3:]
    check(validate_recording(lines2), "decreasing mono_ms must be rejected")
    check(validate_recording(lines[:-1]), "a missing footer must be rejected")
    ev = json.loads(lines[1])
    ev["source"] = "other"
    check(validate_recording(lines[:1] + [json.dumps(ev)] + lines[2:]), "an unknown source must be rejected")
    syn = sample_recording(os.path.join(tmp, "syn.jsonl"), True, "SYNTHETIC: made up")
    check(validate_recording(open(syn).read().splitlines()) == [], "a labelled synthetic recording must validate")
    nolabel = sample_recording(os.path.join(tmp, "syn2.jsonl"), True, "made up")
    check(validate_recording(open(nolabel).read().splitlines()), "a synthetic recording without the SYNTHETIC label must be rejected")

    # single writer: concurrent sources get one strictly increasing seq
    rec = Recording(os.path.join(tmp, "w.jsonl"), make_header("short", "kind-a", "1", "c"))
    ts = [threading.Thread(target=lambda n=n: [rec.emit("marker", "step", {"step": str(n), "scenario_step": j}) for j in range(50)]) for n in range(4)]
    [t.start() for t in ts]
    [t.join() for t in ts]
    rec.close("completed", [])
    check(validate_recording(open(os.path.join(tmp, "w.jsonl")).read().splitlines()) == [], "concurrent writers produced an invalid recording")

    # masking: every category, stable placeholders, tokens in screen text
    home, user = os.path.expanduser("~"), getpass.getuser()
    m = Masker([os.path.join(tmp, "repo")], [r"ZZ-\d+"])
    host = socket.gethostname()
    samples = {
        "email": "mail me at jane.doe@example.com now",
        "api_key": "key s" "k-abcdef1234567890XYZ and g" "hp_abcdefghijklmnop1234",
        "bearer": "Authorization: Bearer abcdefghij1234567890",
        "jwt": "t ey" "JhbGciOiJIUzI1NiJ9.ey" "JzdWIiOiIxMjM0NTY3ODkwIn0.abcDEF_123-xyz",
        "seyal_secret": "SEYAL_PANE_TOKEN=s3cr3tvalue123 and TOK=hunter2hunter2",
        "ipv4": "from 192.168.10.44 port",
        "uuid": "id 123e4567-e89b-12d3-a456-426614174000 end",
        "hex": "hash " + "ab12" * 10,
        "longtoken": "blob " + "Qx9" * 14 + "ZZ",
        "repo_path": "cd " + os.path.join(tmp, "repo", "src"),
        "custom": "extra ZZ-12345 marker",
    }
    if len(host) >= 3:
        samples["hostname"] = f"on {host} today"
    if len(user) >= 3:
        samples["username"] = f"hello {user}!"
    samples["home"] = "see " + os.path.join(home, "project") if home not in ("", "/") else "see x"
    for cat, s in samples.items():
        got = m.text(s)
        check(got != s and f"<{cat}-" in got or cat in ("repo_path", "home", "hostname", "username") and got != s, f"mask category {cat} did not change {s!r} -> {got!r}")
    check("sk-abcdef1234567890XYZ" not in m.text(samples["api_key"]) and "ghp_" not in m.text(samples["api_key"]), "api keys leaked")
    check("s3cr3tvalue123" not in m.text(samples["seyal_secret"]) and "hunter2hunter2" not in m.text(samples["seyal_secret"]), "SEYAL secrets leaked")
    check(m.text("a@b.example") == m.text("a@b.example") and m.text("a@b.example") != m.text("c@d.example"), "placeholders must be stable and distinct")
    check("<repo>/src" in m.text(samples["repo_path"]), "repo path should become <repo>")
    if len(user) >= 3:
        check(user not in m.text(samples["username"]), "username leaked")
    # a token inside screen text of a recording is caught, the original is untouched
    secret = "sk-liveSECRETvalue9876543210"
    os.makedirs(os.path.join(tmp, "run", "short-kind-a"))
    rpath = sample_recording(os.path.join(tmp, "run", "short-kind-a", "recording.jsonl"), text=f"Welcome\n> token {secret}\nmail me@example.com")
    before = open(rpath).read()
    outs, review = mask_recordings(recordings_under(os.path.join(tmp, "run")), base=os.path.join(tmp, "run"))
    masked = open(outs[0]).read()
    check(secret not in masked and "me@example.com" not in masked, "token or email left in masked screen text")
    check(json.loads(masked.splitlines()[0])["masked"] is True, "masked header flag missing")
    check(open(rpath).read() == before, "the original recording was modified")
    rv = open(review).read()
    check("api_key=1" in rv and "email=1" in rv and "Welcome" in rv, f"REVIEW.md lacks counts or snapshot lines: {rv[:300]}")
    check(validate_recording(masked.splitlines()) == [], "masked recording invalid")

    # refusal of an in-repo output dir
    os.makedirs(os.path.join(tmp, "fakerepo", ".git"))
    try:
        check_out_dir(os.path.join(tmp, "fakerepo", "deep", "out"))
        check(False, "an output dir inside a git work tree must be refused")
    except Aborted:
        pass
    check_out_dir(os.path.join(tmp, "plain-out"))

    # plan output and --yes not skipping the plan
    ns = argparse.Namespace(agent=None, scenario=None, seyal_bin=os.path.join(tmp, "nobin"), out=os.path.join(tmp, "o"), install_hooks=False, yes=True)
    kinds, ids = select(ns, agents, scenarios)
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        print_plan(ns, agents, scenarios, kinds, ids)
    text = buf.getvalue()
    for needle in ("YOUR OWN subscription", "usage limits", "no telemetry", "outside any git checkout", "literally:", "Without --install-hooks"):
        check(needle in text, f"plan output lacks {needle!r}")
    buf = io.StringIO()
    try:
        with contextlib.redirect_stdout(buf):
            cmd_run(ns)
        check(False, "run without built binaries must stop")
    except Aborted:
        pass
    check("YOUR OWN subscription" in buf.getvalue() and "PLAN" in buf.getvalue(), "--yes must still print the plan")
    check(not os.path.exists(os.path.join(tmp, "o")), "run created output before checks passed")
    ns.out = os.path.join(tmp, "fakerepo", "out")
    try:
        cmd_run(ns)
        check(False, "run with an in-repo --out must be refused")
    except Aborted:
        pass

    # shim spool round trip with a fake client (stdin and argv forwarded, exit code returned, env never recorded)
    fake = os.path.join(tmp, "fake-ctl")
    with open(fake, "w") as f:
        f.write('#!/bin/sh\nprintf "%s|" "$SEYAL_SOCKET" "$@" > "$0.out"\ncat >> "$0.out"\nexit 7\n')
    os.chmod(fake, 0o700)
    spool, shim = os.path.join(tmp, "spool"), os.path.join(tmp, "shim")
    write_shim(shim, spool, fake, "/iso/core.sock")
    reader = SpoolReader(spool)
    env = dict(os.environ, SEYAL_PANE_TOKEN="tok-must-not-be-recorded", SEYAL_SOCKET="/user/real.sock")
    r = subprocess.run([shim, "agent", "hook", "kind-a", "Stop"], input=b'{"hook_event_name":"Stop"}', env=env)
    check(r.returncode == 7, f"shim must return the client's exit code, got {r.returncode}")
    got = open(fake + ".out").read()
    check(got.startswith("/iso/core.sock|agent|hook|kind-a|Stop|") and got.endswith('{"hook_event_name":"Stop"}'), f"shim did not forward socket/argv/stdin: {got!r}")
    spooled = open(spool).read()
    check("tok-must-not-be-recorded" not in spooled and "real.sock" not in spooled, "shim recorded environment values")
    ev = reader.read_new()
    check(len(ev) == 1 and ev[0][1] == "Stop" and ev[0][2]["stdin"] == {"hook_event_name": "Stop"} and ev[0][2]["argv"] == ["agent", "hook", "kind-a", "Stop"], f"spool read wrong: {ev}")
    check(reader.read_new() == [], "spool lines must be read once")
    for argv, stdin, want in ((["agent", "report", "working"], '{"hook_event_name":"UserPromptSubmit"}', "UserPromptSubmit"), (["agent", "report", "idle"], "", "idle")):
        with open(spool, "a") as f:
            f.write(json.dumps({"t_ms": 1, "argv": argv, "stdin": stdin}) + "\n")
        got = reader.read_new()
        check(len(got) == 1 and got[0][1] == want and got[0][2]["argv"] == argv, f"report event name for {argv}: {got}")
    # merged ordering through the single writer: hook time decides position among later emits
    rec = Recording(os.path.join(tmp, "m.jsonl"), make_header("short", "kind-a", "1", "c"))
    t0 = rec.t0_wall
    rec.emit("marker", "step", {"step": "a", "scenario_step": 0}, at_wall=t0 + 0.010)
    rec.emit("hook", "UserPromptSubmit", {"argv": []}, at_wall=t0 + 0.020)
    rec.emit("hook", "Stop", {"argv": []}, at_wall=t0 + 0.015)  # late arrival never moves time backwards
    rec.close("completed", [])
    rows = [json.loads(l) for l in open(os.path.join(tmp, "m.jsonl")).read().splitlines()]
    check([r.get("seq") for r in rows[1:-1]] == [1, 2, 3] and rows[3]["mono_ms"] >= rows[2]["mono_ms"], "writer must keep seq and mono_ms ordered")
    check(redact_secrets({"ctx": {"token": "abc", "client": "c1"}}) == {"ctx": {"token": "<redacted>", "client": "c1"}}, "token fields must be redacted at record time")

    check(abs(rows[3]["data"].get("shim_ms", -99) - 15) <= 1 and rows[3]["mono_ms"] >= rows[3]["data"].get("shim_ms", 0), f"the shim's true time must be kept as data.shim_ms: {rows[3]}")

    # A rejected prompt must not turn a later idle screen into a completed scenario.
    refused_path = os.path.join(tmp, "refused-prompt.jsonl")
    refused = Recording(refused_path, make_header("short", "kind-a", "1", "c"))
    fake_prompt_daemon = argparse.Namespace(spool=spool, ctl=lambda *_: (4, {"error": "blocked"}))
    runner = Runner(
        fake_prompt_daemon, agents["standin"], {"steps": [
            {"verb": "prompt", "prompt": "short"},
            {"verb": "marker", "label": "unreachable"},
        ]}, refused, tmp, "standin", False,
    )
    result, why = runner.run()
    refused.close(result, [why])
    with open(refused_path, encoding="utf-8") as f:
        recorded = f.read()
    check(result == "blocked" and "exit 4" in why and "unreachable" not in recorded,
          "a refused prompt must stop the scenario after recording the refusal")

    # A required wait gates the *next* input. Only optional observations may be missed.
    stalled = argparse.Namespace(spool=spool, ctl=lambda *a, **kw: (0, {"state": "working"}))
    for index, wait in enumerate([
        {"verb": "wait_text", "regex": "absent", "timeout": 0},
        {"verb": "wait_state", "states": ["idle"], "timeout": 0},
        {"verb": "wait_quiet", "secs": 1, "max": 0},
        {"verb": "wait_text", "regex": "absent", "optional": True, "timeout": 0},
    ]):
        p = os.path.join(tmp, f"wait-{index}.jsonl")
        recording = Recording(p, make_header("short", "kind-a", "1", "c"))
        runner = Runner(stalled, agents["standin"], {"steps": [
            wait, {"verb": "marker", "label": "next step"},
        ]}, recording, tmp, "standin", False)
        result, why = runner.run()
        recording.close(result, runner.notes + ([why] if why else []))
        with open(p, encoding="utf-8") as f:
            recorded = f.read()
        optional = bool(wait.get("optional"))
        check(result == ("completed" if optional else "blocked") and ("next step" in recorded) == optional,
              f"only an optional wait can continue without a match: {wait}")
        rows = [("s", "k", result)]
        check(run_exit_code(False, [], rows) == (0 if optional else 1), "unmet required waits fail the run")
        check(run_exit_code(True, ["w"], rows) == 130 and run_exit_code(False, ["w"], rows) == 3,
              "interrupt and cleanup codes take precedence")

    # masking additions (S4)
    mk = Masker([], [], ["Jane Q Public"])
    cases = {
        "password=": "export DB_PASS" "WORD=hunter2hunter and more",
        "token:": 'curl -d "api_k' 'ey: AbCd1234efGh" now',
        "json": '{"auth_' 'token": "zzz-secret-value-1"}',
        "ASIA": "k AS" "IAABCDEFGHIJKLMNOP end",
        "glpat": "t glp" "at-abcdefghij1234567890 end",
        "stripe": "k s" "k_live_abcdefgh12345678 and p" "k_test_abcdefgh12345678",
        "slack": "t xo" "xb-1234567890-abcdefghij end",
        "ghpat": "t github" "_pat_11ABCDEFG0abcdefghijkl_mnop end",
        "name": "author Jane Q Public wrote",
    }
    leaks = {"password=": "hunter2hunter", "token:": "AbCd1234efGh", "json": "zzz-secret-value-1", "ASIA": "AS" "IAABCDEFGHIJKLMNOP", "glpat": "abcdefghij1234567890",
             "stripe": "abcdefgh12345678", "slack": "1234567890-abcdefghij", "ghpat": "11ABCDEFG0abcdefghijkl", "name": "Jane Q Public"}
    for k, txt in cases.items():
        check(leaks[k] not in mk.text(txt), f"mask leak for {k}: {mk.text(txt)!r}")
    split = "output:\n  Zk3" + "a9Qx" * 3 + "\n  Lm4" + "b8Wz" * 2 + "\ndone"
    ms = mk.text(split)
    check("Zk3a9Qx" not in ms and "Lm4b8Wz" not in ms and "Lm4" not in ms, f"a secret split across a wrapped line leaked: {ms!r}")
    check("the quick\n  brown fox" == mk.text("the quick\n  brown fox"), "ordinary wrapped prose must be left alone")
    mo = mk.text("see /Users/bobby/work and /home/alice99/x and /Users/Shared/y")
    check("bobby" not in mo and "alice99" not in mo and "/Users/Shared/y" in mo, f"other users' paths: {mo!r}")
    mh = mk.value({"argv": ["agent", "hook"], "stdin": {"session_to" "ken": "abcdef123456", "prompt": "run with --password=correcthorse"}})
    check("abcdef123456" not in json.dumps(mh) and "correcthorse" not in json.dumps(mh), f"hook payload secrets leaked: {mh}")
    old_env = {k: os.environ.get(k) for k in ("GIT_CONFIG_GLOBAL", "GIT_CONFIG_NOSYSTEM")}
    try:
        gc = os.path.join(tmp, "gitconfig")
        with open(gc, "w") as f:
            f.write("[user]\n\tname = Selftest Display Name\n")
        os.environ["GIT_CONFIG_GLOBAL"], os.environ["GIT_CONFIG_NOSYSTEM"] = gc, "1"
        check(git_user_name() == "Selftest Display Name", f"git user.name not read: {git_user_name()!r}")
    finally:
        for k, v in old_env.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
    # REVIEW.md lists hook payload and input text; mask --out refuses a work tree
    os.makedirs(os.path.join(tmp, "run2", "x"))
    r2 = Recording(os.path.join(tmp, "run2", "x", "recording.jsonl"), make_header("short", "kind-a", "1", "c"))
    r2.emit("hook", "Stop", {"argv": ["agent", "hook", "kind-a", "Stop"], "stdin": {"prompt": "REVIEWME payload password=sekrit999"}})
    r2.emit("input", "prompt", {"text": "INPUTLINE one\nline2", "prompt_id": "short"})
    r2.close("completed", [])
    _o, rv2 = mask_recordings(recordings_under(os.path.join(tmp, "run2")), base=os.path.join(tmp, "run2"), strings=["REVIEWNAME"], use_git_name=False)
    rvt = open(rv2).read()
    check("REVIEWME payload" in rvt and "INPUTLINE one" in rvt and "sekrit999" not in rvt, f"REVIEW.md lacks hook/input text or leaks: {rvt[:400]}")
    try:
        mask_recordings(recordings_under(os.path.join(tmp, "run2")), out=os.path.join(tmp, "fakerepo", "m"), use_git_name=False)
        check(False, "mask --out inside a git work tree must be refused")
    except Aborted:
        pass

    # run: output folder modes (S5), hook cleanup (B1) and interruption (B2) with fakes
    fakebin = os.path.join(tmp, "fbin")
    os.makedirs(fakebin)
    for exe in ("seyald", "seyalctl"):
        with open(os.path.join(fakebin, exe), "w") as f:
            f.write("#!/bin/sh\nexit 1\n")
        os.chmod(os.path.join(fakebin, exe), 0o700)
    pre = os.path.join(tmp, "pre-existing")
    os.makedirs(pre)
    os.chmod(pre, 0o755)
    ns2 = argparse.Namespace(agent=["standin"], scenario=["short"], seyal_bin=fakebin, out=pre, install_hooks=False, yes=True)
    with contextlib.redirect_stdout(io.StringIO()):
        try:
            cmd_run(ns2)
        except Aborted:
            pass
    check(os.stat(pre).st_mode & 0o777 == 0o755, "run --out must not chmod a pre-existing directory")
    runs = [x for x in os.listdir(pre)]
    check(len(runs) == 1 and os.stat(os.path.join(pre, runs[0])).st_mode & 0o777 == 0o700, "the per-run directory must be 0700")
    ns2.out = os.path.join(tmp, "fresh-out")
    with contextlib.redirect_stdout(io.StringIO()):
        try:
            cmd_run(ns2)
        except Aborted:
            pass
    check(os.stat(ns2.out).st_mode & 0o777 == 0o700, "a directory this run created must be 0700")

    class FakeDaemon:
        def __init__(self, fail_uninstall=False, fail_install=False):
            self.calls, self.fail_u, self.fail_i, self.spool = [], fail_uninstall, fail_install, os.path.join(tmp, "fspool")

        def ctl(self, action, args=None, timeout=60):
            self.calls.append((action, dict(args or {})))
            if action == "hooks.install":
                return (1, {"error": "x"}) if self.fail_i else (0, {"applied": True, "would_change": True})
            if action == "hooks.uninstall":
                if (args or {}).get("confirm"):
                    return (0, {"applied": not self.fail_u})
                return 0, {"would_change": self.fail_u, "file": "/home/x/.agent/settings.json"}
            return 0, {}

    ag = dict(agents["standin"], hooks_preinstalled=False, hooks_settings=[".recorder-selftest-never", "settings.json"], hooks_agent="kind-a", kind="kind-a")
    fa = {"kind-a": ag}
    errbuf = io.StringIO()
    with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(errbuf):
        fd = FakeDaemon()
        w = remove_installed_hooks(fd, fa, ["kind-a"])
        fd2 = FakeDaemon(fail_uninstall=True)
        w2 = remove_installed_hooks(fd2, fa, ["kind-a"])
    check(w == [] and [c[0] for c in fd.calls] == ["hooks.uninstall", "hooks.uninstall"] and fd.calls[0][1].get("confirm") is True and "confirm" not in fd.calls[1][1], f"hook cleanup calls: {fd.calls}")
    check(len(w2) == 1 and "MANUAL CLEANUP" in w2[0] and "seyal-hook" in w2[0] and "MANUAL CLEANUP" in errbuf.getvalue(), f"unclean hook removal must warn with manual steps: {w2}")
    nsh = argparse.Namespace(install_hooks=True)
    built, summ, att = [], [], []

    class FakeRunner:
        def __init__(self, *a):
            built.append(a[1]["kind"])
            self.notes = ["step 3: wait_text 'x' timed out"]

        def run(self):
            if len(built) == 1:
                raise Interrupted()
            return "completed", None
    with contextlib.redirect_stdout(io.StringIO()):
        try:
            run_matrix(FakeDaemon(fail_install=True), fa, scenarios, ["kind-a"], ["short"], tmp, "/r", "c", nsh, False, summ, att, FakeRunner)
            check(False, "a failed hooks.install must abort the run")
        except Aborted:
            pass
    check(built == [] and att == ["kind-a"], "no scenario may start after a failed install; the attempt is tracked for cleanup")
    ag2 = dict(agents["standin"], kind="kind-a")
    fb = {"kind-a": ag2, "kind-b": dict(ag2, kind="kind-b")}
    rd = os.path.join(tmp, "rd")
    os.makedirs(rd)
    summ, att = [], []
    with contextlib.redirect_stdout(io.StringIO()):
        intr = run_matrix(FakeDaemon(), fb, scenarios, ["kind-a", "kind-b"], ["short", "approval"], rd, "/r", "c", argparse.Namespace(install_hooks=False), False, summ, att, FakeRunner)
    check(intr is True and built == ["kind-a"] and len(summ) == 1 and summ[0][2] == "aborted", f"an interrupt must stop the whole run: built={built} summary={summ}")
    check(validate_recording(open(summ[0][5] and os.path.join(rd, "short-kind-a", "recording.jsonl")).read().splitlines()) == [], "the interrupted recording must be a closed, valid recording")
    check(json.loads(open(os.path.join(rd, "short-kind-a", "recording.jsonl")).read().splitlines()[-1])["result"] == "aborted", "interrupted recording must end as aborted")
    check(timeout_count(["a timed out", "b", "never went quiet"]) == 2, "timeout counting")

    # no agent names in recorder code
    src = open(os.path.abspath(__file__), encoding="utf-8").read().lower()
    for kind in agents:
        if not agents[kind].get("standin"):
            check(kind not in src, f"recorder code mentions agent name {kind!r}")


def build_parser():
    ap = argparse.ArgumentParser(prog="agent-recorder.py", description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("plan", "run"):
        p = sub.add_parser(name)
        p.add_argument("--agent", action="append")
        p.add_argument("--scenario", action="append")
        p.add_argument("--seyal-bin")
        p.add_argument("--install-hooks", action="store_true")
        p.add_argument("--answer-first-run", action="store_true", help="answer the agents' known first-run dialogs from their data (folder trust of the throwaway repository, hook review)")
        if name == "run":
            p.add_argument("--out")
            p.add_argument("--yes", action="store_true", help="skip typing the confirmation; the plan is still printed")
    p = sub.add_parser("acp", help="qualify an authenticated local ACP profile in a throwaway repository")
    p.add_argument("--agent", required=True, help="kind declared in the profile")
    p.add_argument("--manifest", required=True, help="local ACP profile without credentials")
    p.add_argument("--scenario", choices=("tasks", "resume", "decline"), required=True)
    p.add_argument("--seyal-bin")
    p.add_argument("--yes", action="store_true", help="confirm live model usage and synthetic worktree checks")
    p = sub.add_parser("mask")
    p.add_argument("path")
    p.add_argument("--out")
    p.add_argument("--mask-regex", action="append")
    p.add_argument("--mask-string", action="append", help="a literal string to mask (a name, an account); repeatable")
    p = sub.add_parser("validate")
    p.add_argument("files", nargs="+")
    sub.add_parser("selftest")
    return ap


def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)
    if argv and argv[0] == "_shim":
        return shim_main(argv[1:])
    args = build_parser().parse_args(argv)
    try:
        if args.cmd == "acp":
            return acp_checks()["run"](args, sys.modules[__name__])
        return {"plan": cmd_plan, "run": cmd_run, "mask": cmd_mask, "validate": cmd_validate, "selftest": lambda _a: selftest()}[args.cmd](args)
    except Aborted as e:
        print(f"error: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
