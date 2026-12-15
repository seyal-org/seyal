---
title: Agent browser
description: Inspect and interact with web pages from Seyal's agent tools.
---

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

Take a fresh snapshot after navigation and use its new references. When finished, run `seyal --ctl browser.close '{"browser":"BROWSER_ID"}'`. If you are using the separate headless runtime, replace `seyal --ctl` with `seyalctl`.

Seyal uses a temporary browser profile for each instance. Web pages and their resources can make network requests. See [privacy and data](/help/support/#local-data-and-privacy).
