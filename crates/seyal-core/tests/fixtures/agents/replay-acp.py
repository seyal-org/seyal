"""Replay one recorded ACP permission turn over stdio. No tools are executed."""

import json
from pathlib import Path
import sys


def send(message):
    print(json.dumps(message), flush=True)


def receive():
    return json.loads(sys.stdin.readline())


def exchange(method, response, expected_params=None):
    request = receive()
    assert request["jsonrpc"] == "2.0", request
    assert request["method"] == method, request
    if expected_params is not None:
        assert request["params"] == expected_params, request
    send(dict(response, id=request["id"]))


recorded = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
exchange("initialize", recorded["initialize"])
exchange("session/new", recorded["session_new"])

prompt = receive()
assert prompt["jsonrpc"] == "2.0", prompt
assert prompt["method"] == recorded["prompt"]["method"], prompt
assert prompt["params"] == recorded["prompt"]["params"], prompt
if "tool_started" in recorded:
    send(recorded["tool_started"])
send(recorded["permission"])

decision = receive()
assert type(decision["id"]) is type(recorded["selected"]["id"]), decision
assert decision == recorded["selected"], decision
send(recorded["tool_update"])
send(dict(recorded["finished"], id=prompt["id"]))

# Keep the session connected until the runtime closes the adapter.
for line in sys.stdin:
    request = json.loads(line)
    assert request["method"] == "session/close", request
    assert request["params"]["sessionId"] == recorded["session_new"]["result"]["sessionId"], request
    send({"jsonrpc": "2.0", "id": request["id"], "result": {}})
    break
