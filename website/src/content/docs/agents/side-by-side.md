---
title: "Run two agents side by side"
description: "Start two agents, wait for one to need you, answer it, hand work to the other, and take over safely."
---

This walkthrough follows two agents in one window: start them, wait until one needs you, answer, check the result, hand work over, and take control when you must. It uses **fixture agents**, short shell scripts that behave like an agent. No provider account, key or network is involved, so you can run every step. Real agents report the same way, but their detection and states have **not** been qualified end to end for this release; see [release status](/help/release-status/).

**Time:** about ten minutes. **Needs:** Seyal running (open it once, or `seyal --service`).

## 1. Create the fixture agent

```sh
mkdir -p ~/seyal-fixture && cd ~/seyal-fixture
cat > fake-agent.sh <<'SH'
#!/bin/sh
# Fixture that behaves like an agent. It is not a real provider.
seq=0
report() { seq=$((seq+1)); printf '{"token":"%s","seq":%s,"state":"%s","message":"%s"}\n' "$SEYAL_AGENT_TOKEN" "$seq" "$1" "$2" >> "$SEYAL_AGENT_REPORT"; }
report working "writing the change"
sleep 2
report blocked "needs your answer"
printf 'Apply the change? [y/n] '
read answer
printf '\033[2J\033[H\nApplied (%s)\n' "$answer"
report done "finished: $answer"
sleep 60
SH
chmod +x fake-agent.sh
```

Seyal gives each agent it starts a private channel, including `SEYAL_AGENT_NAME`, `SEYAL_AGENT_TOKEN` and `SEYAL_AGENT_REPORT`. The agent reports by appending one JSON line `{token, seq, state, message?}` to that file. The token belongs to that agent only; do not print or log it.

## 2. Start it and wait for it

```sh
seyal --ctl agent.start '{"name":"implement","argv":["'"$PWD"'/fake-agent.sh"],"cwd":"'"$PWD"'"}'
seyal --ctl agent.wait '{"agents":["implement"],"until":["blocked"],"timeout_ms":10000}'
```

Expected result: `agent.start` names the agent and its `session` (for example `s4`). Within about two seconds `agent.wait` returns `"satisfied": true` with `"state": "blocked"`.

```sh
seyal --ctl agent.list
```

`state` is `blocked`, `reported_message` is `needs your answer`, and the indicator reads "needs you". `agent.wait` also tells you that `idle` or `done` does not mean the task succeeded. Read the pane and check the work yourself.

## 3. Answer it

Click the pane and type, or send the text from the CLI. Replace `s4` with your session:

```sh
seyal --ctl session.send_text '{"session":"s4","text":"y\n"}'
seyal --ctl agent.wait '{"agents":["implement"],"until":["done"],"timeout_ms":10000}'
```

Expected result: `"satisfied": true` and the state `done` with the message `finished: y`.

### A prompt still on screen wins over a report

Seyal shows what it sees, not only what an agent claims. If the question is still visible when the agent reports `done`, the pane stays `blocked` ("needs you") and `agent.wait` for `done` times out, even though the report arrived. That is why the fixture clears the screen after the answer. A real agent that leaves its prompt on screen can look blocked until the screen changes. Trust the pane.

## 4. Hand work to a second agent

Start a second agent the same way with the name `review`, then:

```sh
seyal --ctl agent.handover '{"from":"implement","to":"review","task":"Review the new tests","context":{"notes":"fixture"}}'
seyal --ctl agent.handovers
```

Expected result: `"delivery": "queued"`, and the list shows task `t1`. Delivery waits until the receiver is ready and nobody is typing in its pane. A handover excludes credentials, conversation history and terminal history. Queued is not delivered: check the receiver's state before sending again. Closing the sender while a handover is queued orphans the task (`agent.close` reports it under `orphaned_tasks`). The handover text tells the receiver to report with `$SEYAL_CLI agent result`. The fixture does not report a result, so the task stays unanswered. The result action is `agent.result`.

## 5. Take over and give back

```sh
seyal --ctl agent.attach '{"agent":"review","holder":"me"}'
seyal --ctl agent.prompt '{"agent":"review","text":"hello"}'
seyal --ctl agent.release '{"agent":"review","holder":"me"}'
```

While you hold the agent, automation is refused: the prompt returns `taken_over: review is controlled by me; automation is refused until it is released`. Release it with the same holder name.

## 6. Clean up

```sh
seyal --ctl agent.close '{"agent":"implement"}'
seyal --ctl agent.close '{"agent":"review"}'
```

`agent.close` ends the agent's process. Remove `~/seyal-fixture` when you are done.

## If something does not match

- **`seyal` exits with status 2:** an argument is mistyped. Use `seyal --help` for launch modes and `seyal --ctl help` for actions.
- **`agent.wait` times out on `done`:** read the pane. A visible prompt keeps it blocked (above).
- **`$SEYAL_CLI` is empty:** Seyal could not find `seyalctl`. Use the report file shown above, or `seyal --ctl agent.report '{"agent":"NAME","state":"working"}'`.

## What this does not cover

Real agent CLIs, their accounts and their detection; remote agents; and long-running reliability. Those are not verified for this release.
