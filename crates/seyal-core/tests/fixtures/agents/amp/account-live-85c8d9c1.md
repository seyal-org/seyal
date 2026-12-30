# Signed-in Amp low-credit refusal

The coordinator ran Amp in low mode through Seyal build `85c8d9c1` on 31 December 2026. The account refused the turn for low credit. While the payment dialog was open, the pane was blocked for input and offered no approval keys. After Escape, the observed state was reported failed. The pane's screen lifecycle was idle.

`account-live-error-events.jsonl` retains the masked plugin events, including the raw `agent.end` payload with `status: error`. `account-hook-agent-error.json` extracts that exact payload for replay. `account-live-failed-state.json` records the resulting state. The final run did not record its CLI version separately. The earlier `497edab1` run records a working handover, result, and export-backed transcript observation in `account-live-497edab1.md`.
