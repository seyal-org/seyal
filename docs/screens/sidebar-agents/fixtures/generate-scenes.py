#!/usr/bin/env python3
"""Build sidebar scenes from the bundled profiles and their masked recordings."""

import argparse
import json
import re
import shutil
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
CORE = HERE.parents[3] / "crates/seyal-core"
PROFILES = CORE / "src/agents/profiles"
CAPTURES = CORE / "tests/fixtures/agents"

STATES = {
    "approval": "needs-you",
    "input": "needs-input",
    "working": "working",
    "background": "background",
    "done": "done",
    "failed": "failed",
    "idle": "idle",
    "unknown": "unknown",
}
REPLAY = (
    "stty -echo; IFS= read -r ready || exit 1; "
    "paint() { printf '\\033[2J\\033[H'; cat \"$1\"; }; paint \"$1\"; "
    "if [ \"$#\" -gt 1 ]; then IFS= read -r ready || exit 1; paint \"$2\"; fi; exec sleep 90"
)


def read_toml(path):
    return tomllib.loads(path.read_text())


def action(method, **params):
    return {"action": method, "params": params}


def dimensions(case, source):
    if source.name.endswith(".cells.json"):
        screen = json.loads(source.read_text())
        return screen["cols"], len(screen["rows"])
    width = re.search(r"(?<!\d)(48|80|120|160)(?!\d)", source.stem)
    return int(width[1]) if width else 80, 24


def prefer(kind, case):
    source = CAPTURES / kind / case["file"]
    styled = source.name.endswith(".cells.json")
    return (
        "event" in case,
        not styled,
        case["state"] == "idle" and "welcome" in source.name,
        abs(dimensions(case, source)[0] - 80) if styled else 0,
    )


def turn_outcome(profile, path):
    """Read the same final-outcome field as the transcript hook in Core."""
    outcome = profile["transcript"]["outcome"]

    def field(row, path):
        for key in path:
            row = row.get(key) if isinstance(row, dict) else None
        return row

    record = outcome["record"]
    for line in reversed(path.read_text().splitlines()):
        row = json.loads(line)
        if field(row, record["path"]) != record["equals"]:
            continue
        reason = field(row, outcome["reason"])
        if reason in outcome["failed"]:
            return "failed"
        completed = outcome.get("completed_when")
        if reason == outcome["completed"] and (
            completed is None or field(row, completed["path"]) == completed["equals"]
        ):
            return "idle"
        break
    raise ValueError(f"{path}: no terminal outcome in recorded transcript")


def hook_step(kind, profile, case, name, seq):
    event = case["event"]
    hooks = profile["integration"]["hooks"]
    rule = next(h for h in hooks["events"] if h["event"] == event)
    source = CAPTURES / kind / case["file"]
    if transcript := case.get("transcript"):
        # Embedded snapshots have no pane-token socket for the paired transcript hook.
        # Replay the verdict from the transcript paired with this recorded event.
        recorded = turn_outcome(profile, CAPTURES / kind / transcript)
        expected_report = "idle" if case["state"] == "done" else case["state"]
        if recorded != expected_report:
            raise ValueError(f"{name}: recorded transcript outcome is {recorded}")
        return {
            **action("agent.report", agent=name, state=recorded, seq=seq),
            "transcript": f"{kind}/{transcript}",
        }
    if rule["report"] != "hook":
        return action("agent.report", agent=name, state=rule["report"], seq=seq)
    return {
        **action("pane.report", seq=seq, hook={
            "kind": kind, "event": event, "fields": json.loads(source.read_text()),
        }),
        "target_agent": name,
    }


def screen_steps(start, kind, case):
    source = CAPTURES / kind / case["file"]
    cols, rows = dimensions(case, source)
    start["captures"] = [capture(kind, case)]
    start["params"]["argv"] = ["/bin/sh", "-c", REPLAY, "scene-replay", "FRAME"]
    return [
        action("session.resize", session="focused", cols=cols, rows=rows, client="scene-replay"),
        {"wait_ms": 60},
        action("agent.prompt", agent=start["params"]["name"], text="fixture turn")
        if case["state"] == "failed"
        else action("session.send_key", session="focused", key="Enter"),
        {"wait_ms": 1800 if case["state"] == "idle" else 120},
    ]


def capture(kind, case):
    return {"file": f"{kind}/{case['file']}", "cursor": case.get("cursor")}


def row_steps(kind, profile, case, *, marks=False, work=None, working_hook=None, idle=None):
    state = case["state"]
    name = f"{kind}-{STATES[state]}" if marks else STATES[state]
    start = action(
        "agent.start", name=name, kind=kind, placement="tab", cwd="REPO",
        workspace="created", focus=True, argv=["/bin/sh", "-c", "exec sleep 90"],
    )
    start.update(expected=state, evidence=f"{kind}/{case['file']}")
    steps = [start]
    if state == "done":
        start["work_evidence"] = f"{kind}/{work['file']}"
        steps.extend(screen_steps(start, kind, work))
        start["captures"].append(capture(kind, idle))
        start["params"]["argv"].append("FRAME")
        if working_hook:
            steps.append(hook_step(kind, profile, working_hook, name, 1))
        steps.append({"assert_agent_state": {"agent": name, "state": "working"}})
    elif "event" in case:
        steps.extend([{"wait_ms": 60}, hook_step(kind, profile, case, name, 1)])
    else:
        steps.extend(screen_steps(start, kind, case))
    return steps


def write_scene(path, label, rows, *, stops=(), sidebar_width=34):
    steps = [
        action("settings.set", key="ui.sidebar_width", value=sidebar_width),
        action("settings.set", key="activity.min_age_secs", value=0),
        {**action("workspace.create", name=label, focus=True), "bare": True},
    ]
    for row in rows:
        steps.extend(row)
    steps.extend(stops)
    steps.extend([{"wait_ms": 1400}, {"snapshot": "OUT"}])
    path.write_text("[\n" + ",\n".join("  " + json.dumps(step, ensure_ascii=False) for step in steps) + "\n]\n")


def generate(folder):
    profiles = []
    for path in PROFILES.glob("*.toml"):
        profile = read_toml(path)
        if profile["id"] != "generic":
            profiles.append(profile)
    marks = []
    folder.mkdir(parents=True, exist_ok=True)
    for profile in sorted(profiles, key=lambda p: (p.get("order", 0), p["id"])):
        kind = profile["id"]
        cases = read_toml(CAPTURES / kind / "cases.toml")
        rows = {}
        for state in STATES:
            matches = [case for case in cases.get("case", []) if case["state"] == state]
            if state == "idle":
                matches = [case for case in matches if case["file"].endswith(".cells.json")]
            limit = cases.get("limits", {}).get(state)
            if not matches or (limit and limit["status"] == "none"):
                reason = f"{limit['status']}: {limit['reason']}" if limit else (
                    "no styled composer capture" if state == "idle" else "no recorded case"
                )
                print(f"{kind} {state}: omitted ({reason})")
                continue
            rows[state] = min(matches, key=lambda case: prefer(kind, case))
        if kind != "bob":
            stops = []
            if (done := rows.get("done")) and "idle" in rows:
                working = [case for case in cases["case"] if case["state"] == "working"]
                work = min((case for case in working if "event" not in case), key=lambda case: prefer(kind, case))
                # Advance the off-focus pane from recorded work to its empty composer.
                # For non-hook replay, let observed work outlast Core's brief-work interval.
                stops.append({"wait_ms": 3100})
                working_hook = next((case for case in working if "event" in case), None)
                stops.extend([
                    {**hook_step(kind, profile, done, "done", 2), "assert_unfocused": "done"},
                ])
                idle = rows["idle"]
                cols, height = dimensions(idle, CAPTURES / kind / idle["file"])
                if (cols, height) != dimensions(work, CAPTURES / kind / work["file"]):
                    stops.append({
                        **action("session.resize", cols=cols, rows=height, client="scene-replay"),
                        "target_agent": "done",
                    })
                stops.extend([
                    {**action("session.send_key", key="Enter"), "target_agent": "done"},
                    {"wait_ms": 1800},
                ])
            else:
                work = None
                working_hook = None
                if done:
                    del rows["done"]
                    print(f"{kind} done: omitted (no styled composer capture)")
            write_scene(
                folder / f"kind-{kind}.tpl.json", profile["display"],
                (row_steps(kind, profile, case, work=work, working_hook=working_hook, idle=rows.get("idle")) for case in rows.values()),
                stops=stops,
            )
        # Each bundled kind has an input recording, including kinds with only pre-login evidence.
        if rows:
            marks.append(row_steps(kind, profile, rows.get("input") or next(iter(rows.values())), marks=True))
    write_scene(folder / "kind-marks.tpl.json", "Agent marks", marks, sidebar_width=50)


def styled_ansi(screen):
    parts = ["\x1b[?25l"]
    for index, row in enumerate(screen["rows"], 1):
        parts.append(f"\x1b[{index};1H")
        wide = False
        style = None
        for text, fr, fg, fb, br, bg, bb, flags in row:
            if wide:
                wide = False
                continue
            wide = bool(flags & 16)
            cell_style = (fr, fg, fb, br, bg, bb, flags & 143)
            if cell_style != style:
                attrs = "".join(f";{sgr}" for bit, sgr in [(1, 1), (2, 3), (4, 4), (8, 9), (128, 2)] if flags & bit)
                parts.append(f"\x1b[0{attrs};38;2;{fr};{fg};{fb};48;2;{br};{bg};{bb}m")
                style = cell_style
            parts.append(text or " ")
    parts.append("\x1b[0m")
    if cursor := screen.get("cursor"):
        parts.append(f"\x1b[{cursor['y'] + 1};{cursor['x'] + 1}H\x1b[?25h")
    return "".join(parts).encode()


def prepare(source, destination, repo, png):
    """Stage the files consumed by this scene and resolve its private paths."""
    def replace(value):
        if isinstance(value, str):
            return {"REPO": str(repo), "OUT": str(png)}.get(value, value)
        if isinstance(value, list):
            return [replace(item) for item in value]
        if isinstance(value, dict):
            return {key: replace(item) for key, item in value.items()}
        return value

    steps = replace(json.loads(source.read_text()))
    for step in steps:
        captures = step.get("captures", [])
        for index, frame in enumerate(captures, -len(captures)):
            fixture = CAPTURES / frame["file"]
            staged = destination.parent / "captures" / frame["file"]
            staged.parent.mkdir(parents=True, exist_ok=True)
            if fixture.name.endswith(".cells.json"):
                staged = staged.with_suffix(".ansi")
                staged.write_bytes(styled_ansi(json.loads(fixture.read_text())))
            else:
                shutil.copyfile(fixture, staged)
                if frame["cursor"] is not None:
                    row, col = frame["cursor"]
                    cursor = f"\x1b[{row};{col}H\x1b[?25h" if (row, col) != (0, 0) else "\x1b[?25l"
                    with staged.open("ab") as output:
                        output.write(cursor.encode())
            step["params"]["argv"][index] = str(staged)
    destination.write_text(json.dumps(steps, ensure_ascii=False))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", type=Path, default=HERE)
    parser.add_argument("--prepare", nargs=4, type=Path, metavar=("TEMPLATE", "SCRIPT", "REPO", "PNG"))
    args = parser.parse_args()
    if args.prepare:
        prepare(*args.prepare)
    else:
        generate(args.output_dir)


if __name__ == "__main__":
    main()
