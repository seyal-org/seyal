---
title: Agent browser
description: Inspect and interact with web pages from Seyal's agent tools.
---

Use the agent browser to check a local web app, reproduce a user journey, or see why a click failed. It runs on the same machine as the Seyal runtime.

## Requirements

Install a Chromium-family browser where the Seyal runtime runs. If discovery fails, set `[browser] executable` to the browser's path in your [configuration](/configure/configuration/). The currently verified surface is headless Linux.

## Inspect a page

Use the [CLI action catalog](/reference/cli/) or the granted [MCP tools](/reference/mcp/) to discover browser actions and their parameters.

Open a page and use the returned `browser` value in place of `BROWSER_ID`:

```sh
seyal --ctl browser.open '{"url":"https://example.com/"}'
seyal --ctl browser.snapshot '{"browser":"BROWSER_ID"}'
```

The snapshot lists accessible elements and their references. Use the reference of the specific link or button you intend to click. For example, if the snapshot shows `ref=e3`:

```sh
seyal --ctl browser.click '{"browser":"BROWSER_ID","ref":"e3"}'
seyal --ctl browser.snapshot '{"browser":"BROWSER_ID"}'
```

Take a fresh snapshot after navigation and use its new references. If you are using the separate headless runtime, replace `seyal --ctl` with `seyalctl`.

## See what happened

The results from click, fill, and navigation include new errors and dialogs. Use `browser.events` to read console messages, page errors, and failed requests, and `browser.screenshot` to save a PNG for visual review. Use `browser.wait` to wait for a piece of text or a URL change before checking the result.

```sh
seyal --ctl browser.events '{"browser":"BROWSER_ID"}'
seyal --ctl browser.screenshot '{"browser":"BROWSER_ID"}'
```

For a human-guided review, `browser.open` accepts `headed:true` on a host with a graphical browser environment. `browser.pick` lets the person point to an element and returns its reference to the agent. Headed operation is currently unqualified.

When finished, run `seyal --ctl browser.close '{"browser":"BROWSER_ID"}'`. Seyal uses a temporary browser profile for each instance. Web pages and their resources can make network requests. See [privacy and data](/help/support/#local-data-and-privacy).
