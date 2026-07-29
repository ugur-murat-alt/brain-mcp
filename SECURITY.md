# Security Policy

## Reporting a vulnerability

Please report security vulnerabilities privately through GitHub Security Advisories for this repository. Do not open a public issue containing exploit details, credentials, private vault data, or production database samples.

Include:

- affected commit/version,
- reproduction steps using synthetic data,
- expected and observed authorization boundary,
- whether the issue can mutate SQLite, FTS, audit events, ownership, scope, or authority.

## Deployment boundary

Brain MCP is local-first software. The web service should remain bound to loopback unless it is placed behind an independently configured authentication and access-control layer.

Agent MCP registrations must not enable trusted human confirmation. Actor, owner, and scope policy must come from trusted process configuration rather than request arguments.

Never attach a real vault, SQLite store, backup, access token, or client configuration containing secrets to a public report.
