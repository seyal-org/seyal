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

## Run an action on a schedule

A schedule runs one action at a fixed interval (`every_ms`, at least 1000) or once at a given time (`at_ms`, in milliseconds since 1970). It runs while the service runs, and it is still there after a restart.

```sh
seyal --ctl schedule.add '{"name":"hourly tests","action":"job.start","params":{"argv":["./test.sh"],"cwd":"/absolute/path/to/project"},"every_ms":3600000}'
seyal --ctl schedule.list
```

An action that only reads runs without approval. Any other action waits until you approve it. The approval covers that exact action and its parameters. Replace `SCHEDULE_ID` with the returned `schedule` value:

```sh
seyal --ctl schedule.approve '{"id":"SCHEDULE_ID"}'
seyal --ctl schedule.remove '{"id":"SCHEDULE_ID"}'
```

By default, a run missed while the service was stopped is skipped. Set `"catchup":"run_once"` to run it once afterwards. Set `max_runs` to stop after a number of runs. A schedule also stops when its action is refused or fails 5 times in a row. Change that number with `max_failures`. `schedule.list` shows the next run, the number of runs and the last outcome.

## Give a job a secret

Register where the secret is kept and which programs may receive it. Seyal stores the reference and never the value. A name can use letters, digits and underscores, and each program must already exist at its absolute path. The source can be a macOS keychain item, a file, or an environment variable of the service.

```sh
seyal --ctl secret.set '{"name":"deploy_token","source":{"kind":"keychain","service":"deploy","account":"me"},"allow":["/absolute/path/to/deploy"]}'
seyal --ctl secret.job '{"argv":["/absolute/path/to/deploy"],"secrets":[{"name":"deploy_token","env":"DEPLOY_TOKEN"}]}'
```

The job receives the value as an environment variable. It can still print it, so allow only programs you trust.

## Run without a window

Jobs keep running after you close the desktop window if the service stays up. See [session state](/terminal/session-state/). To run jobs on a machine without a desktop window, use [Seyal Core](/reference/headless/) and replace `seyal --ctl` with `seyalctl`. A caller needs the appropriate [MCP grant](/reference/mcp/) or CLI scope to start or cancel jobs.
