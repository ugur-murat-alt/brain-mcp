# AI Memory Runtime Delivery Plan

## Product goal

Turn Brain-MCP into a client-independent local memory runtime shared by Hermes, OpenCode, and other agentic systems. Keep one graph and one SQLite store while preserving who originated a thought, which agent captured or interpreted it, and whether a claim is user-asserted, sourced, or agent-derived.

Human-readable notes remain the durable comprehension surface. Stable IDs, revisions, event history, ranking signals, and audit data remain in SQLite.

## Invariants

1. One physical store and one relational graph; agent scopes are not separate brains.
2. `origin_actor`, `captured_by`, `interpreted_by`, and `confirmed_by` are distinct.
3. The human-readable body contains natural prose, context, meaning, and explained links—not JSON/audit dumps.
4. Agent interpretation never silently becomes a user assertion.
5. Updates are append-only events plus revision-checked current projections; no silent overwrite.
6. Recall is explainable and works without embeddings.
7. Working memory can expire from default recall without deleting history.
8. Human-confirmed/pinned memory never decays automatically.
9. Existing Markdown import, graph, layout, and MCP contracts remain compatible.

## Vertical slices

### Slice 4A — Memory identity and capture

- Schema v9 migration.
- Stable `memory_id`.
- Type, authority, actor roles, scope, lifecycle state, quality signals, TTL, and pin.
- Append-only creation event.
- Natural-language title/body/context/why-it-matters fields.
- `memory_capture` MCP tool.

**Gate:** new/v8 migration tests, capture policy tests, database read-back, release MCP discovery and real capture call.

### Slice 4B — Explainable recall

- Literal FTS index over title/body/context.
- Deterministic score components: text, context, recency/freshness, importance, confidence, pin, reuse, stale/contradiction penalties.
- Scope filtering and working-memory expiry.
- `memory_recall` returns score plus component explanation.

**Gate:** ranking fixture proves relevant current trusted memory beats stale/contradicted text-only memory.

### Slice 4C — Consolidation and contradiction

- Typed relations: supports, contradicts, supersedes, derived_from, about, used_in.
- Candidate review and revision-CAS promotion.
- Preserve old versions and reasons.
- `memory_consolidate`, `memory_review`, and audit checkpoint.

### Slice 4D — Adaptation and lifecycle

- Explicit feedback and successful-use reinforcement.
- Bounded salience updates.
- Decay to stale/archive, never destructive deletion by default.
- Pinned/human-confirmed exemptions.

### Slice 4E — Cross-client adoption

- Same stdio binary and state root for Hermes and OpenCode.
- Client identity passed as `captured_by`, not encoded in a separate store.
- Real discovery/capture/recall smoke tests from both clients.

## Verification ladder

1. Focused RED/GREEN behavior test.
2. Full Rust tests and formatting.
3. Release binaries.
4. v8 → v9 migration against a copied real database.
5. Real stdio MCP initialization, tool discovery, capture, recall.
6. SQLite read-back of memory and event rows.
7. Checkpoint/readable projection inspection.
8. Existing Brain Web health and graph regression.

## Completion language

Each verified vertical slice may be called complete. The overall memory product is complete only after slices 4A–4E and cross-client verification pass.
