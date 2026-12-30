# Signed-in Amp replay evidence

The coordinator ran Amp in low mode through Seyal build `497edab1`. The fresh pane became idle during the welcome animation. `amp-welcome-80.cells.json` records that composer. The coordinator observed a handover using `rule:composer-idle` and a claimed result of `handed`. The condensed recording `account-live-handover.json` preserves that observation for the PTY replay. The separate raw receipt `handover-t1.raw.json` was retrieved after restoration. It records the claimed result, pending settlement, and lists the task as orphaned.

The coordinator also observed working state, a plugin session ID bound to the target pane, export-backed transcript text `ready`, and a failed state from `agent.end` with status `error`. These observations came from the coordinator's run report. The supplied capture bundle includes no separate raw response for those four observations. Existing working, plugin, and export fixtures record those mechanisms from earlier runs.

The low-credit capture highlights the payment choice. The Error capture shows retry and dismissal choices. Both screens require input in the pane. The PTY replay checks that they hold automation and offer no approval keys.

The command approval prompts were triggered by the user permission rule `ask '*'`, as shown in the recorded dialog. The file-edit pane showed no approval prompt. The removed after-deny capture duplicated the resume capture and showed a command that had run.
