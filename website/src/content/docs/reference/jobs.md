---
title: Background jobs
description: Run a command beside your terminals and collect its output, exit status, or cancellation result.
---

Use a managed job for commands such as tests and builds that need their own output and exit status. Use a pane for interactive programs that need a terminal.

## Start a job

This example runs a harmless command. Replace its argument list and working directory to run your project’s test command.

```sh
seyal --ctl job.start '{"argv":["printf","%s\n","job is running"]}'
```

Copy the returned job ID. Pass the executable and arguments as separate strings in `argv`. Supply `cwd` to run from a particular checkout.

## Wait for results

Replace `JOB_ID` with the returned ID:

```sh
seyal --ctl job.list
seyal --ctl job.wait '{"job":"JOB_ID","timeout_ms":30000}'
seyal --ctl job.output '{"job":"JOB_ID","tail_bytes":4096}'
```

A wait timeout leaves the job running. Use `job.get` to check its state and exit result. Use `job.cancel` if you intend to terminate it, and inspect the result for any surviving processes. Job output is bounded and retained for a limited time. Save logs you need for longer outside Seyal.

## Run without a window

Jobs keep running after you close the desktop window if the service stays up. See [session state](/terminal/session-state/). To run jobs on a machine without a desktop window, use [Seyal Core](/reference/headless/) and replace `seyal --ctl` with `seyalctl`. A caller needs the appropriate [MCP grant](/reference/mcp/) or CLI scope to start or cancel jobs.
