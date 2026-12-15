# Security policy

Report vulnerabilities privately, never in a public issue or PR.

- Use [private vulnerability reporting](https://github.com/seyal-org/seyal/security/advisories/new) when the form is available.
- If the form is unavailable, contact a maintainer privately. You can open a public issue asking for a private reporting channel. Leave vulnerability details and logs out of that request.
- Response: the maintainers acknowledge within 7 days, triage (severity, affected release, fix owner) within 14 days, and fix or document a mitigation before public disclosure. Triage owner: the `seyal-org` repository owners.
- Dependency advisories, licence or source violations, and expired exceptions are handled by `make audit` and the exception ledger (`scripts/supply-chain-exceptions.toml`), see `docs/engineering.md`.
