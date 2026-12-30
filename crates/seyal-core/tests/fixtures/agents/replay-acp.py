"""Replay recorded ACP permission turns over stdio. No tools are executed."""

import json
from pathlib import Path
import sys


def send(message):
    print(json.dumps(message), flush=True)


def receive():
    return json.loads(sys.stdin.readline())


def exchange(method, response):
    request = receive()
    assert request["jsonrpc"] == "2.0", request
    assert request["method"] == method, request
    send(dict(response, id=request["id"]))


def replay_turn(turn):
    prompt = receive()
    assert prompt == dict(turn["prompt"], id=prompt["id"]), prompt
    if "tool_started" in turn:
        send(turn["tool_started"])
    send(turn["permission"])

    decision = receive()
    assert type(decision["id"]) is type(turn["selected"]["id"]), decision
    assert decision == turn["selected"], decision
    send(turn["tool_update"])
    send(dict(turn["finished"], id=prompt["id"]))


recorded = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
exchange("initialize", recorded["initialize"])
exchange("session/new", recorded["session_new"])

replay_turn(recorded)
for turn in recorded.get("following_turns", []):
    replay_turn(turn)

if close := recorded.get("session_close"):
    request = receive()
    assert request == dict(close["request"], id=request["id"]), request
    Path(sys.argv[2]).touch()
    send(dict(close["response"], id=request["id"]))
else:
    # Keep the session connected until the runtime closes the adapter.
    for line in sys.stdin:
        request = json.loads(line)
        assert request["method"] == "session/close", request
        assert request["params"]["sessionId"] == recorded["session_new"]["result"]["sessionId"], request
        send({"jsonrpc": "2.0", "id": request["id"], "result": {}})
        break
