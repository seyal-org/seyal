---
title: Agent browser
description: Inspect and interact with web pages from Seyal's agent tools.
---

## Requirements

Install a Chromium-family browser where the Seyal runtime runs. If discovery fails, set `[browser] executable` to the browser's path in your [configuration](/configure/configuration/). The currently verified surface is headless Linux.

## Inspect a page

Use the [CLI action catalog](/reference/cli/) or the granted [MCP tools](/reference/mcp/) to discover browser actions and their parameters.

1. Open a browser session with `browser.open`.
2. Use `browser.snapshot` to read page structure and get element references.
3. After interacting, take another snapshot if the page has changed. Use the new references for subsequent actions.
4. Close the browser session with `browser.close` when finished.

Seyal uses a temporary browser profile for each instance. Web pages and their resources can make network requests. See [privacy and data](/help/support/#local-data-and-privacy).
