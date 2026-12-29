---
title: Plugin marketplace
description: Browse a pinned local plugin index and stage an entry for approval.
---

Seyal reads a marketplace index from a local file in an authorized directory. Obtain the file and its SHA-256 checksum from a source you trust. The pinned checksum identifies the exact index you reviewed.

## Pin and browse an index

Ask a caller with admin scope to pin the file. Replace the example path and checksum with the ones you verified.

```sh
seyal --ctl market.index '{"path":"/absolute/path/to/index.json","sha256":"VERIFIED_SHA256"}'
seyal --ctl market.list
```

The listing shows plugin names, versions, descriptions, and manifest checksums. Seyal verifies the index again each time you use it. If it reports `hash_mismatch`, review the changes and obtain a trusted checksum before pinning the new index.

## Install and activate a plugin

Choose a name from the list. Seyal stages the first index entry with that name when you omit the version.

```sh
seyal --ctl market.install '{"name":"example"}'
```

On the development branch, pass the exact version string from the index to choose a specific entry. A missing version match returns `not_found`. (**Not in release 2026.12.16**)

| Choose a version | Availability |
| --- | --- |
| `seyal --ctl market.install '{"name":"example","version":"1.0.0"}'` | **Not in release 2026.12.16** |

Seyal verifies the entry's manifest and stages the plugin. Open the pending approval, review the requested actions, and approve it if you want to proceed. Then activate the staged plugin with `seyal --ctl plugin.activate '{"name":"example"}'`.

## Remove an entry from use

Use `market.unpin` with admin scope to forget the index. Use `plugin.list` to inspect installed plugins and `plugin.remove` to remove a particular plugin. Unpinning and removing are separate actions.

See [Plugins](/configure/plugins/) for lifecycle and integrity errors.
