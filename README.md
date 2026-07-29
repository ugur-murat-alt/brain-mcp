# Brain MCP

A local-first, policy-aware MCP server and AI memory runtime for Markdown knowledge bases.

Brain MCP keeps a single canonical SQLite graph/store while separating actor, owner, scope, authority, provenance, lifecycle, and audit information at record level. It can be shared by multiple stdio MCP clients without giving request payloads authority over identity or access policy.

## Highlights

- **23 MCP tools** for search, graph navigation, context packs, controlled Markdown updates, and memory lifecycle operations.
- **Zero-trust process policy**: actor, owner, and allowed scopes are loaded server-side; request fields are not identity evidence.
- **Explainable recall** using FTS, authority, confidence, freshness, importance, salience, lifecycle, actor, scope, and explicit graph anchors.
- **Controlled memory lifecycle**: candidate capture, revision-bound promotion, evidence-idempotent reinforcement, contradiction, supersession, archive, and deterministic decay.
- **Fail-closed SQLite safety**: schema validation, foreign-key checks, RFC3339 timestamp validation, FTS drift detection, and explicit transactional repair.
- **Human-readable projections**: Markdown remains a comprehension surface; SQLite remains the canonical machine model.
- **Local graph UI** bound to `127.0.0.1` by default.

## Requirements

- Rust `1.97.1` or newer
- A Markdown vault/directory
- SQLite FTS5 support is bundled through `rusqlite`

## Build and test

```bash
cargo fmt --all --check
cargo test --all-targets
cargo build --release --bins
python3 scripts/stdio-memory-smoke.py
```

The release binaries are:

```text
target/release/brain-mcp
target/release/brain-web
target/release/brain-native-import
```

## Run the MCP server

Brain MCP intentionally fails closed when memory policy is missing.

```bash
export OBSIDIAN_VAULT_PATH="$HOME/Brain"
export BRAIN_MCP_STATE_DIR="$HOME/.local/share/brain-mcp/index"
export BRAIN_MCP_ACTOR_ID="agent:my-client"
export BRAIN_MCP_OWNER_ID="user:owner"
export BRAIN_MCP_ALLOWED_SCOPES="shared,project/*,session/my-client/*"

target/release/brain-mcp
```

`BRAIN_MCP_STATE_DIR` points to the index directory. The canonical store is created in the sibling path:

```text
$HOME/.local/share/brain-mcp/native/brain.sqlite3
```

### Example stdio MCP registration

```json
{
  "brain": {
    "command": "/absolute/path/to/brain-mcp",
    "args": [],
    "env": {
      "OBSIDIAN_VAULT_PATH": "/absolute/path/to/vault",
      "BRAIN_MCP_STATE_DIR": "/absolute/path/to/state/index",
      "BRAIN_MCP_ACTOR_ID": "agent:my-client",
      "BRAIN_MCP_OWNER_ID": "user:owner",
      "BRAIN_MCP_ALLOWED_SCOPES": "shared,project/*,session/my-client/*"
    }
  }
}
```

Do **not** enable trusted human confirmation in an ordinary agent registration. A request containing `confirm=true`, `confirmed_by=user:*`, `owner_id`, or `actor_id` is not proof of identity.

## Brain Web

```bash
export OBSIDIAN_VAULT_PATH="$HOME/Brain"
export BRAIN_MCP_STATE_DIR="$HOME/.local/share/brain-mcp/index"
target/release/brain-web
```

Then open [http://127.0.0.1:8787](http://127.0.0.1:8787). Do not expose the service publicly without an explicit authentication and access-control layer.

## Storage and migrations

- Current schema: **v10**
- New stores (`v0`) are initialized automatically.
- Tested automatic migrations: **v8 → v10** and **v9 → v10**.
- Schemas v1–v7 and future versions fail closed without mutation.
- FTS is a projection of `memory_items`, not canonical data. Drift blocks opening until an explicit transactional repair is performed.

Always take an online SQLite backup before migration or repair.

## Security model

- Agent capture cannot directly create `human_confirmed` authority.
- Capture-time `confirmed_by` is rejected.
- Human promotion is revision-bound and default-deny at the MCP policy boundary.
- Owner and scope filters are applied in SQL before the recall candidate limit.
- Memory-ID mutations verify ownership before access.
- Reinforcement requires unique evidence and never promotes authority.
- Archive and supersession preserve history; they do not hard-delete canonical records.
- Malformed persisted timestamps, schema drift, foreign-key corruption, and FTS drift fail closed.

See [SECURITY.md](SECURITY.md) for reporting guidance.

## Project layout

```text
src/native_store.rs       SQLite schema, migrations, memory lifecycle and recall
src/lib.rs                MCP tools and server-side access policy
src/main.rs               stdio server entry point
src/bin/brain-web.rs      local graph UI service
src/bin/brain-native-import.rs
assets/                   local web assets
scripts/stdio-memory-smoke.py
tests/                    graph model tests
```

## License

Apache License 2.0. See [LICENSE](LICENSE).
