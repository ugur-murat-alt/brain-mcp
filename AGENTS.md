# Brain MCP Engineering Agent Contract

## Roles

- `default` Hermes profile is the orchestrator and acceptance owner. It decomposes work, assigns workers, reviews evidence, and makes merge/release recommendations.
- `coder` is a dedicated implementation agent operating in an isolated Kanban workspace. It never approves its own work.
- `reviewer` performs independent read-only review in a separate context and reproduces tests. It does not silently patch findings.
- `release` runs deterministic release and rollback gates. It does not implement features or authorize publication.

## Workflow

1. Every code change begins as a Brain-MCP Kanban task with explicit acceptance criteria.
2. Use one branch/worktree per task. Parallel workers must never share a writable directory.
3. The coder follows RED → GREEN → REFACTOR, runs targeted tests, records changed files and evidence, then blocks the task with `review-required:`.
4. The reviewer checks the complete diff and reruns relevant tests. Blocking findings return to the coder through durable Kanban comments.
5. Release verification is a separate task after review. Passing unit tests alone is never a release decision.
6. Only the orchestrator may propose merge/release to the user. Push, merge, GitHub release, production mutation, and public exposure require explicit authorization.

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
