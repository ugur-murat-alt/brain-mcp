# Brain MCP Engineering Agent Contract

## Roles

- `default` is the user-facing personal assistant. It receives the user's intent, creates a concise engineering brief, delegates to `orchestrator`, monitors the board, checks blockers, and reports decisions/results to the user. It does not directly implement substantial product changes.
- `orchestrator` is the dedicated engineering control plane. It decomposes briefs, routes durable Kanban work to specialists, manages review handoffs and blockers, and synthesizes evidence without implementing product code.
- `coder` is a dedicated implementation agent operating in an isolated Kanban workspace. It never approves its own work.
- `reviewer` performs independent read-only review in a separate context and reproduces tests. It does not silently patch findings.
- `release` runs deterministic release and rollback gates. It does not implement features or authorize publication.

## Workflow

1. The personal assistant turns the user's request into a brief and delegates it to the named `orchestrator` profile.
2. Every code change begins as a Brain-MCP Kanban task with explicit acceptance criteria created or routed by the orchestrator.
3. Use one branch/worktree per task. Parallel workers must never share a writable directory.
4. The coder follows RED → GREEN → REFACTOR, runs targeted tests, records changed files and evidence, then blocks the task with `review-required:`.
5. The orchestrator inspects the evidence and routes the blocked task to the reviewer; blocking findings return to the coder through durable Kanban comments.
6. Release verification is a separate task after review. Passing unit tests alone is never a release decision.
7. The orchestrator reports evidence and recommendations to the personal assistant. The personal assistant communicates with the user and monitors progress.
8. Push, merge, GitHub release, production mutation, and public exposure require explicit user authorization.

## Required local gates

```bash
cargo fmt --all --check
cargo test --all-targets
cargo build --release --bins
python3 scripts/stdio-memory-smoke.py
```

Run narrower regression tests first when developing. Do not weaken or skip existing tests to make a task pass.

## Security invariants

- MCP request identity fields are untrusted; actor, owner, scope, and human-confirmation capability come from server-side policy.
- Memory capture cannot directly create human-confirmed authority.
- Owner/scope authorization is applied before recall candidate limits.
- Agent evidence cannot impersonate direct user feedback.
- Contradiction, supersession, and archive preserve lifecycle/audit history; no silent overwrite or hard delete.
- SQLite is canonical; Markdown and FTS are projections. Projection drift fails closed and repair is explicit and transactional.
- Timestamp inputs are RFC3339 and compared as instants.
- Migrations, concurrent writers, backup/restore, checksums, secrets, and rollback are release gates.

## Repository hygiene

Never commit credentials, user configuration, vault contents, production SQLite files, backups, personal paths/data, build outputs, or release binaries. Keep public fixtures generic. Do not rewrite published history or force-push without explicit approval.
