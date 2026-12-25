#!/usr/bin/env python3
"""Keep one GitHub issue in step with the macOS tests on main (.github/workflows/ci-macos.yml).

A failure opens the issue, or comments on the open one when the failing commit is new. A pass closes
it. The issue is found by its title and its author (the workflow's own bot), so nobody else's issue
is ever changed.

Usage: macos-main-report.py success|failure | --self-test
Environment: GITHUB_REPOSITORY, GITHUB_SHA, GITHUB_RUN_ID, GITHUB_SERVER_URL; `gh` needs GH_TOKEN.
"""
import json
import os
import subprocess
import sys

TITLE = "macOS tests are failing on main"
BOT = "github-actions[bot]"
MAX_COMMITS = 50


def gh(method, path, **fields):
    cmd = ["gh", "api", "-X", method, path]
    if method == "GET":
        for k, v in fields.items():
            cmd += ["-f", f"{k}={v}"]
        body = None
    else:
        cmd += ["--input", "-"]
        body = json.dumps(fields)
    out = subprocess.run(cmd, input=body, stdout=subprocess.PIPE, text=True, check=True).stdout
    return json.loads(out) if out.strip() else None


def commits_since_pass(api, repo, sha):
    """(last commit that passed or None, its successors up to `sha`)."""
    runs = api("GET", f"repos/{repo}/actions/workflows/ci-macos.yml/runs", branch="main", status="success", per_page="1")
    if not runs["workflow_runs"]:
        return None, []
    base = runs["workflow_runs"][0]["head_sha"]
    return base, api("GET", f"repos/{repo}/compare/{base}...{sha}")["commits"]


def describe(repo, server, sha, run_id, base, commits):
    text = f"`test (macos-26)` failed on {sha}.\n\nRun: {server}/{repo}/actions/runs/{run_id}\n\n"
    if base is None:
        return text + "No earlier pass of this workflow is recorded.\n"
    if not commits:
        return text + "This commit passed before, so a flaky test is likely.\n"
    text += f"Commits since the last pass ({server}/{repo}/compare/{base}...{sha}):\n\n"
    # An indented block: a commit title is shown as is, and never mentions a person or closes an issue.
    for c in commits[-MAX_COMMITS:]:
        text += f"    {c['sha'][:9]} {c['commit']['message'].splitlines()[0] if c['commit']['message'] else ''}\n"
    if len(commits) > MAX_COMMITS:
        text += f"\n{len(commits) - MAX_COMMITS} earlier commits are not listed.\n"
    return text


def report(api, result, env):
    repo, sha = env["GITHUB_REPOSITORY"], env["GITHUB_SHA"]
    server, run_id = env["GITHUB_SERVER_URL"], env["GITHUB_RUN_ID"]
    found = api("GET", f"repos/{repo}/issues", state="open", creator=BOT, per_page="100")
    issue = next((i for i in found if i["title"] == TITLE and i["user"]["login"] == BOT and "pull_request" not in i), None)
    if result == "success":
        if issue is None:
            return "passed, no open issue"
        path = f"repos/{repo}/issues/{issue['number']}"
        api("POST", f"{path}/comments", body=f"`test (macos-26)` passed on {sha}.\n\nRun: {server}/{repo}/actions/runs/{run_id}\n")
        api("PATCH", path, state="closed", state_reason="completed")
        return f"closed #{issue['number']}"
    if issue is not None:
        path = f"repos/{repo}/issues/{issue['number']}"
        # A commit that is already reported and fails again adds nothing.
        seen = [issue["body"] or ""]
        for page in range(1, 11):
            batch = api("GET", f"{path}/comments", per_page="100", page=str(page))
            seen += [c["body"] or "" for c in batch if c["user"]["login"] == BOT]
            if len(batch) < 100:
                break
        if any(f"failed on {sha}." in s for s in seen):
            return f"#{issue['number']} already reports {sha}"
    body = describe(repo, server, sha, run_id, *commits_since_pass(api, repo, sha))
    if issue is not None:
        api("POST", f"{path}/comments", body=body)
        return f"commented on #{issue['number']}"
    return f"opened #{api('POST', f'repos/{repo}/issues', title=TITLE, body=body)['number']}"


def self_test():
    env = {"GITHUB_REPOSITORY": "o/r", "GITHUB_SHA": "b" * 40, "GITHUB_RUN_ID": "7", "GITHUB_SERVER_URL": "https://x"}
    ours = {"number": 5, "title": TITLE, "user": {"login": BOT}, "body": "`test (macos-26)` failed on " + "a" * 40 + "."}
    commit = {"sha": "c" * 40, "commit": {"message": "Fix it @someone (#1)\n\nbody"}}

    def run(result, issues=(), comments=(), passes=("a" * 40,), commits=(commit,)):
        writes = []

        def api(method, path, **f):
            if method != "GET":
                writes.append((method, path, f))
                return {"number": 9}
            if path.endswith("/comments"):
                return list(comments)
            if path.endswith("/issues"):
                return list(issues)
            if path.endswith("/runs"):
                return {"workflow_runs": [{"head_sha": s} for s in passes]}
            return {"commits": list(commits)}

        report(api, result, env)
        return writes

    opened = run("failure")
    assert [w[:2] for w in opened] == [("POST", "repos/o/r/issues")], opened
    assert "\n    ccccccccc Fix it @someone (#1)\n" in opened[0][2]["body"], opened
    assert "No earlier pass" in run("failure", passes=())[0][2]["body"]
    assert "flaky" in run("failure", commits=())[0][2]["body"]
    assert "10 earlier commits" in run("failure", commits=[commit] * 60)[0][2]["body"]
    assert [w[1] for w in run("failure", [ours])] == ["repos/o/r/issues/5/comments"]
    again = {"user": {"login": BOT}, "body": f"`test (macos-26)` failed on {'b' * 40}."}
    assert run("failure", [ours], [again]) == []
    assert run("success") == []
    assert [w[0] for w in run("success", [ours])] == ["POST", "PATCH"]
    # Someone else's issue with the same title is left alone.
    theirs = {**ours, "user": {"login": "someone"}}
    assert run("success", [theirs]) == []
    assert run("failure", [theirs])[0][1] == "repos/o/r/issues"
    print("macos-main-report self-test: ok")


def main(argv):
    if argv == ["--self-test"]:
        return self_test()
    if argv not in (["success"], ["failure"]):
        sys.exit(__doc__)
    print(report(gh, argv[0], os.environ))


if __name__ == "__main__":
    main(sys.argv[1:])
