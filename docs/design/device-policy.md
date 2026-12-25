# Administrator device policy (first slice)

Status: first slice implemented on `core/packs-policy`; the schema is a compatibility surface and needs owner approval before a release reads it. Roadmap item E1 ([leadership roadmap](leadership-roadmap.md)). Builds on [packs](core-packs.md) and [consent hardening](consent-hardening.md).

## What it is

A machine administrator can lock a few settings to a safe value. The person using the machine, and any agent running as that person, cannot lift the lock through Seyal. A policy only restricts: it can force a pack off or a consent switch off, it can never turn anything on or grant authority.

## Where it lives and how it is trusted

| Platform | File |
|---|---|
| macOS | `/Library/Application Support/Seyal/policy.json` |
| Other Unix | `/etc/seyal/policy.json` |

Nothing the user controls (environment variable, flag, setting, state directory) names another path. Only the program that builds the runtime can (`Runtime::with_state_and_policy`, for embedders and tests).

The file is trusted only when all hold: it is a regular file, not a symbolic link (opened with `O_NOFOLLOW`, then judged on the open handle); its directory is not a symbolic link; both are owned by root; neither is writable by group or others; it is at most 64 KiB. Ancestors above the directory are not checked.

Read once when the runtime is built. A change applies at the next service start.

macOS configuration profile: the same JSON content as a managed preference is a documented hook (`device_policy` module docs), not implemented. It must read the managed location only, never the user-level preference of the same name. No MDM code exists.

## Content

```json
{"version": 1, "organisation": "Example Ltd", "lock": {"packs.browser": "off", "mcp.grant": false}}
```

`lock` keys and their only allowed value (the safe value): `packs.<id>` is `"off"`; `mcp.grant` and `update.auto_check` are `false`. Any other value for a known key makes the policy invalid (a policy cannot turn something on). An unknown key, at the top or in `lock`, is ignored and reported as a warning, so a newer policy still applies to an older build. `version` must be 1.

## Rules

- **Strictest wins.** Several sources merge by union of locks; every lock has one value, so there is no conflict to resolve.
- **Fail closed.** A source that is present but untrusted (wrong owner, writable, symlink, unreadable, too large, malformed, wrong type) locks every lockable key. It is never ignored. An absent file locks nothing and behaviour is identical to a build without this feature.
- **Overlay, not rewrite.** A locked key reads as its safe value everywhere (`settings.get` reports source `policy`). The person's stored value is untouched, so removing the policy restores their settings.
- **Refusal.** `settings.set` or `settings.reset` of a locked key, and any action of a locked-off pack, fail with the code `locked` (distinct from `disabled`), detail `{policy, key, reason}` plus `organisation` when given, as one JSON object at the end of the message. A config-file edit of a locked key raises no approval request and has no effect. `settings.reset` of a whole section or `all` skips locked keys. `actions.search` marks such actions unavailable with code `locked`. MCP hides tools of a locked-off pack as for any off pack.
- **`policy.status`** (scope `read`, no administrator rights): per source `absent`, `valid` or `untrusted` with the reason, warnings, what is locked and by whom, the lockable keys and an `untrusted` flag.

## What it does not protect

- Tamper resistance exists only when the policy file and its directory are root-owned. If an administrator installs it user-owned, Seyal treats it as untrusted and locks everything, but a same-user process can still delete or replace a user-owned file, and can edit `settings.json` or run another build. The OS user remains the boundary.
- A same-user process that can reach the service socket with `approve` is not stopped from other consent changes outside the locked keys.
- A lock does not stop what is already running before the next service start.
- Locked keys are limited to packs, `mcp.grant` and `update.auto_check`. Network listeners, plugin sources, remote forwards, the authorized file roots and a minimum build are not lockable yet (no setting exists for several of them).

## Open decisions for the owner

1. Approve the schema (file name, `version`, `lock` map, safe values) before any release reads it.
2. Reload without restart (a sweep or `policy.reload`) versus the next service start.
3. Whether group `admin` ownership should count on macOS, and whether ancestors need checking.
4. `seyalctl policy.status` exit status for an untrusted source (the action reports `untrusted`; the CLI does not yet change its exit code).
5. Which further consent keys get a safe value (`timeline.*`, `update.release_source`).
