# Release signing

For maintainers. The desktop release pipeline builds and notarizes the macOS artifact, produces a desktop SBOM and notices, and verifies signed provenance for the exact release bytes. See [release verification](qualification/release-verification.md), [release qualification](qualification/README.md), and [ADR-0004](adr/0004-live-handoff.md) for the related runtime update boundary.

This document also describes the separate offline Core update-manifest flow. `update.check` judges a downloaded release offline: it needs a manifest, its
OpenSSH signature and the public keys to trust. It never downloads or installs, and nothing runs it
on its own. `update.auto_check` is a different thing (the window asking whether a newer release
exists); it stays off by default.

## How a release is checked

`scripts/sign-release.sh` writes `manifest.json` (version, channel, state schema, each archive's
SHA-256 and size) and signs it with `ssh-keygen -Y sign` in the namespace `seyal-release`.
`update.check` then verifies the signature with `ssh-keygen -Y verify` against the signer
`seyal-release` in either the `allowed_signers` file you pass or, without one, the keys in
`crates/seyal-core/release-signers`, which are built into the binary. It also compares the version,
channel, file checksums and state schema. Today `release-signers` holds no key, so a check without
`allowed_signers` reports the signature as not good.

## Set up the key

Do this yourself, on your own machine. Never paste the private key into a chat, an issue or a
tracked file, and do not let a tool generate it for you.

1. Make the key. Give it a passphrase when asked.

   ```sh
   ssh-keygen -t ed25519 -a 100 -C seyal-release -f ~/.ssh/seyal-release
   ```

2. Keep `~/.ssh/seyal-release` (the private half) on your machine, or in the CI secret store if a
   release job is to sign. Back it up somewhere encrypted and offline: without it you cannot sign
   for builds that trust only this key.

3. From the repository root, add the public half, and only it, to the built-in list:

   ```sh
   awk '{print "seyal-release namespaces=\"seyal-release\" " $1 " " $2}' ~/.ssh/seyal-release.pub >> crates/seyal-core/release-signers
   ```

4. Check that the file has one new line that starts with `seyal-release` and contains
   `ssh-ed25519`, run `cargo test -p seyal-core --lib release_signers`, and open a pull request.
   In the same pull request, say in `docs/security.md` and the customer update page
   (`website/src/content/docs/help/updates.md`) that builds now carry the key.

## Sign and check a release

The state schema is `LAYOUT_SCHEMA` in `crates/seyal-core/src/store_schema.rs`.

```sh
sh crates/seyal-core/scripts/sign-release.sh --key ~/.ssh/seyal-release --channel stable --state-schema N --out dist dist/seyal-core-VERSION-TARGET.tar.gz
```

Publish `manifest.json` and `manifest.json.sig` beside the archive. To check them, put the three
files under an authorized file root (`files.roots`) and call `update.check` with `manifest`,
`signature` and `files`. The reply's `signature.trust` says `built-in` or `given`.

## Rotate or revoke

The list may hold several lines. To rotate, add the new public line, ship a release, then remove
the old line in a later one. A build already installed keeps trusting the keys it was built with,
so after a leak, tell users to pass their own `allowed_signers` until they have upgraded.
