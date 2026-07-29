use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Debug)]
pub struct NativeGraphStore {
    database_path: PathBuf,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct ImportResult {
    pub nodes: usize,
    pub resolved_edges: usize,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct GraphSnapshot {
    pub nodes: Vec<NativeNode>,
    pub edges: Vec<(String, String)>,
    pub unresolved_links: Vec<NativeUnresolvedLink>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct NativeUnresolvedLink {
    pub source_path: String,
    pub target_reference: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct NativeNode {
    pub brain_id: String,
    pub path: String,
    pub title: String,
    pub aliases: Vec<String>,
    pub tags: Vec<String>,
    pub updated: Option<String>,
    pub provenance: Option<String>,
    pub confidence: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct LayoutPosition {
    pub brain_id: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub pinned: bool,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct LayoutProfileSnapshot {
    pub profile_id: String,
    pub dimension: i64,
    pub revision: i64,
    pub positions: Vec<LayoutPosition>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct LayoutProposal {
    pub id: String,
    pub profile_id: String,
    pub dimension: i64,
    pub expected_revision: i64,
    pub positions: Vec<LayoutPosition>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct LayoutAuditEntry {
    pub revision: i64,
    pub profile_id: String,
    pub dimension: i64,
    pub node_count: usize,
    pub created_at: String,
}

#[derive(Debug, Default)]
struct NoteMetadata {
    brain_id: Option<String>,
    provenance: Option<String>,
    confidence: Option<f64>,
    aliases: Vec<String>,
    tags: Vec<String>,
    updated: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct MemoryCapture {
    pub memory_type: String,
    pub authority: String,
    pub origin_actor: String,
    pub captured_by: String,
    pub interpreted_by: Option<String>,
    pub confirmed_by: Option<String>,
    pub owner_id: String,
    pub scope: String,
    pub title: String,
    pub body: String,
    pub context: Option<String>,
    pub why_it_matters: Option<String>,
    pub provenance: Option<String>,
    pub confidence: Option<f64>,
    pub freshness_at: Option<String>,
    pub importance: f64,
    pub pinned: bool,
    pub expires_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MemoryItem {
    pub memory_id: String,
    pub revision: i64,
    pub memory_type: String,
    pub authority: String,
    pub origin_actor: String,
    pub captured_by: String,
    pub interpreted_by: Option<String>,
    pub confirmed_by: Option<String>,
    pub owner_id: String,
    pub scope: String,
    pub title: String,
    pub body: String,
    pub context: Option<String>,
    pub why_it_matters: Option<String>,
    pub status: String,
    pub provenance: Option<String>,
    pub confidence: Option<f64>,
    pub freshness_at: Option<String>,
    pub importance: f64,
    pub salience: f64,
    pub pinned: bool,
    pub expires_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MemoryPromotionProposal {
    pub proposal_id: String,
    pub memory_id: String,
    pub expected_revision: i64,
    pub proposed_by: String,
    pub reason: String,
    pub status: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct MemoryReinforcementInput {
    pub memory_id: String,
    pub evidence_id: String,
    pub evidence_type: String,
    pub actor_id: String,
    pub provenance: String,
    pub reason: String,
    pub strength: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MemoryReinforcementResult {
    pub memory: MemoryItem,
    pub evidence_id: String,
    pub applied: bool,
    pub salience_delta: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RecallReasons {
    pub text: f64,
    pub authority: f64,
    pub confidence: f64,
    pub freshness: f64,
    pub importance: f64,
    pub salience: f64,
    pub pin: f64,
    pub same_scope: f64,
    pub actor: f64,
    pub graph_proximity: f64,
    pub status: f64,
    pub contradiction: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MemoryRecallHit {
    pub memory: MemoryItem,
    pub score: f64,
    pub reasons: RecallReasons,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct NativeSearchResult {
    pub path: String,
    pub title: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct NativeNeighbors {
    pub inbound: Vec<String>,
    pub outbound: Vec<String>,
}

impl NativeGraphStore {
    pub fn open(state_dir: impl AsRef<Path>) -> io::Result<Self> {
        let state_dir = state_dir.as_ref();
        fs::create_dir_all(state_dir)?;
        let store = Self {
            database_path: state_dir.join("brain.sqlite3"),
        };
        let mut connection = Connection::open(&store.database_path).map_err(database_error)?;
        connection
            .busy_timeout(std::time::Duration::from_secs(5))
            .map_err(database_error)?;
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(database_error)?;
        if version > CURRENT_SCHEMA_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "native store schema v{version} is newer than supported v{CURRENT_SCHEMA_VERSION}"
                ),
            ));
        }
        if version != 0 && version < 8 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "native store schema v{version} is older than the supported automatic migration floor v8"
                ),
            ));
        }
        migrate(&mut connection).map_err(database_error)?;
        validate_required_schema(&connection)?;
        validate_memory_search(&connection)?;
        validate_memory_timestamps(&connection)?;
        Ok(store)
    }

    pub fn repair_memory_search(state_dir: impl AsRef<Path>) -> io::Result<()> {
        let database_path = state_dir.as_ref().join("brain.sqlite3");
        let mut connection = Connection::open(database_path).map_err(database_error)?;
        connection
            .busy_timeout(std::time::Duration::from_secs(5))
            .map_err(database_error)?;
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(database_error)?;
        if version != CURRENT_SCHEMA_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "memory search repair requires the current schema version",
            ));
        }
        let transaction = connection.transaction().map_err(database_error)?;
        transaction
            .execute("DELETE FROM memory_search", [])
            .map_err(database_error)?;
        transaction
            .execute(
                "INSERT INTO memory_search(memory_id, title, body, context, why_it_matters)
                 SELECT memory_id, title, body, context, why_it_matters FROM memory_items",
                [],
            )
            .map_err(database_error)?;
        validate_memory_search(&transaction)?;
        transaction.commit().map_err(database_error)
    }

    pub fn capture_memory(&self, input: MemoryCapture) -> io::Result<MemoryItem> {
        validate_memory_capture(&input)?;
        let mut connection = self.connection().map_err(database_error)?;
        let transaction = connection.transaction().map_err(database_error)?;
        let memory_id: String = transaction
            .query_row("SELECT 'mem_' || lower(hex(randomblob(16)))", [], |row| {
                row.get(0)
            })
            .map_err(database_error)?;
        let status = if matches!(
            input.authority.as_str(),
            "agent_interpretation" | "working_candidate"
        ) {
            "candidate"
        } else {
            "active"
        };
        let memory = MemoryItem {
            memory_id,
            revision: 1,
            memory_type: input.memory_type,
            authority: input.authority,
            origin_actor: input.origin_actor,
            captured_by: input.captured_by,
            interpreted_by: input.interpreted_by,
            confirmed_by: input.confirmed_by,
            owner_id: input.owner_id,
            scope: input.scope,
            title: input.title,
            body: input.body,
            context: input.context,
            why_it_matters: input.why_it_matters,
            status: status.to_owned(),
            provenance: input.provenance,
            confidence: input.confidence,
            freshness_at: input.freshness_at,
            importance: input.importance,
            salience: input.importance,
            pinned: input.pinned,
            expires_at: input.expires_at,
        };
        transaction
            .execute(
                "INSERT INTO memory_items(
                    memory_id, revision, memory_type, authority, origin_actor, captured_by,
                    interpreted_by, confirmed_by, owner_id, scope, title, body, context,
                    why_it_matters, status, provenance, confidence, freshness_at, importance,
                    salience, pinned, expires_at
                 ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                    ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22
                 )",
                params![
                    memory.memory_id,
                    memory.revision,
                    memory.memory_type,
                    memory.authority,
                    memory.origin_actor,
                    memory.captured_by,
                    memory.interpreted_by,
                    memory.confirmed_by,
                    memory.owner_id,
                    memory.scope,
                    memory.title,
                    memory.body,
                    memory.context,
                    memory.why_it_matters,
                    memory.status,
                    memory.provenance,
                    memory.confidence,
                    memory.freshness_at,
                    memory.importance,
                    memory.salience,
                    memory.pinned,
                    memory.expires_at,
                ],
            )
            .map_err(database_error)?;
        transaction
            .execute(
                "INSERT INTO memory_search(memory_id, title, body, context, why_it_matters)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    memory.memory_id,
                    memory.title,
                    memory.body,
                    memory.context,
                    memory.why_it_matters,
                ],
            )
            .map_err(database_error)?;
        let snapshot = serde_json::to_string(&memory).expect("memory snapshot serializes");
        transaction
            .execute(
                "INSERT INTO memory_events(memory_id, revision, event_type, actor_id, reason, snapshot_json)
                 VALUES (?1, ?2, 'created', ?3, 'initial capture', ?4)",
                params![
                    memory.memory_id,
                    memory.revision,
                    memory.captured_by,
                    snapshot
                ],
            )
            .map_err(database_error)?;
        transaction.commit().map_err(database_error)?;
        Ok(memory)
    }

    pub fn recall_memory(
        &self,
        query: &str,
        scopes: &[&str],
        limit: usize,
        now: &str,
    ) -> io::Result<Vec<MemoryRecallHit>> {
        self.recall_memory_with_context(query, scopes, limit, now, None, None, &[])
    }

    pub fn recall_memory_with_context(
        &self,
        query: &str,
        scopes: &[&str],
        limit: usize,
        now: &str,
        actor_id: Option<&str>,
        active_scope: Option<&str>,
        anchor_memory_ids: &[&str],
    ) -> io::Result<Vec<MemoryRecallHit>> {
        self.recall_memory_with_owner_context(
            query,
            scopes,
            None,
            limit,
            now,
            actor_id,
            active_scope,
            anchor_memory_ids,
        )
    }

    pub fn recall_memory_with_owner_context(
        &self,
        query: &str,
        scopes: &[&str],
        owner_id: Option<&str>,
        limit: usize,
        now: &str,
        actor_id: Option<&str>,
        active_scope: Option<&str>,
        anchor_memory_ids: &[&str],
    ) -> io::Result<Vec<MemoryRecallHit>> {
        let now_instant = parse_rfc3339_timestamp(now, "now")?;
        let Some(fts_query) = fts_literal_query(query) else {
            return Ok(Vec::new());
        };
        if limit == 0 || scopes.is_empty() || now.trim().is_empty() {
            return Ok(Vec::new());
        }
        let connection = self.connection().map_err(database_error)?;
        let anchors = anchor_memory_ids.iter().copied().collect::<HashSet<_>>();
        let mut direct_neighbors = HashSet::new();
        for anchor in &anchors {
            let mut relation_statement = connection
                .prepare(
                    "SELECT source_memory_id, target_memory_id
                     FROM memory_relations
                     WHERE source_memory_id = ?1 OR target_memory_id = ?1",
                )
                .map_err(database_error)?;
            let relations = relation_statement
                .query_map([*anchor], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(database_error)?;
            for relation in relations {
                let (source, target) = relation.map_err(database_error)?;
                if source == *anchor {
                    direct_neighbors.insert(target);
                } else {
                    direct_neighbors.insert(source);
                }
            }
        }
        let scopes_json = serde_json::to_string(scopes).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("memory scopes could not be encoded: {error}"),
            )
        })?;
        let mut statement = connection
            .prepare(
                "SELECT
                    m.memory_id, m.revision, m.memory_type, m.authority, m.origin_actor,
                    m.captured_by, m.interpreted_by, m.confirmed_by, m.owner_id, m.scope,
                    m.title, m.body, m.context, m.why_it_matters, m.status, m.provenance,
                    m.confidence, m.freshness_at, m.importance, m.salience, m.pinned,
                    m.expires_at, bm25(memory_search),
                    (SELECT COUNT(*) FROM memory_relations r
                     WHERE r.relation = 'contradicts'
                       AND (r.source_memory_id = m.memory_id OR r.target_memory_id = m.memory_id))
                 FROM memory_search
                 JOIN memory_items m ON m.memory_id = memory_search.memory_id
                 WHERE memory_search MATCH ?1
                   AND m.status IN ('active', 'candidate', 'stale')
                   AND (m.expires_at IS NULL OR julianday(m.expires_at) > julianday(?2))
                   AND m.scope IN (SELECT value FROM json_each(?3))
                   AND (?4 IS NULL OR m.owner_id = ?4)
                 LIMIT 200",
            )
            .map_err(database_error)?;
        let rows = statement
            .query_map(params![fts_query, now, scopes_json, owner_id], |row| {
                Ok((
                    MemoryItem {
                        memory_id: row.get(0)?,
                        revision: row.get(1)?,
                        memory_type: row.get(2)?,
                        authority: row.get(3)?,
                        origin_actor: row.get(4)?,
                        captured_by: row.get(5)?,
                        interpreted_by: row.get(6)?,
                        confirmed_by: row.get(7)?,
                        owner_id: row.get(8)?,
                        scope: row.get(9)?,
                        title: row.get(10)?,
                        body: row.get(11)?,
                        context: row.get(12)?,
                        why_it_matters: row.get(13)?,
                        status: row.get(14)?,
                        provenance: row.get(15)?,
                        confidence: row.get(16)?,
                        freshness_at: row.get(17)?,
                        importance: row.get(18)?,
                        salience: row.get(19)?,
                        pinned: row.get(20)?,
                        expires_at: row.get(21)?,
                    },
                    row.get::<_, f64>(22)?,
                    row.get::<_, i64>(23)?,
                ))
            })
            .map_err(database_error)?;
        let mut hits = Vec::new();
        for row in rows {
            let (memory, rank, contradiction_count) = row.map_err(database_error)?;
            if !scopes.iter().any(|scope| *scope == memory.scope) {
                continue;
            }
            let authority = match memory.authority.as_str() {
                "human_confirmed" => 0.35,
                "human_asserted" => 0.3,
                "sourced_observation" => 0.24,
                "agent_interpretation" => 0.08,
                _ => 0.0,
            };
            let freshness = match memory.freshness_at.as_deref() {
                Some(value) => {
                    let fresh_at = parse_rfc3339_timestamp(value, "stored freshness_at")?;
                    let age = now_instant - fresh_at;
                    if !age.is_negative() && age.whole_days() <= 365 {
                        0.1
                    } else {
                        0.0
                    }
                }
                None => 0.0,
            };
            let reasons = RecallReasons {
                text: 1.0 / (1.0 + rank.abs()),
                authority,
                confidence: memory.confidence.unwrap_or(0.0) * 0.2,
                freshness,
                importance: memory.importance * 0.25,
                salience: memory.salience * 0.15,
                pin: if memory.pinned { 0.2 } else { 0.0 },
                same_scope: active_scope
                    .filter(|scope| *scope == memory.scope)
                    .map_or(0.0, |_| 0.15),
                actor: actor_id
                    .filter(|actor| {
                        *actor == memory.origin_actor
                            || *actor == memory.captured_by
                            || *actor == memory.owner_id
                            || memory.interpreted_by.as_deref() == Some(*actor)
                            || memory.confirmed_by.as_deref() == Some(*actor)
                    })
                    .map_or(0.0, |_| 0.12),
                graph_proximity: if anchors.contains(memory.memory_id.as_str()) {
                    0.25
                } else if direct_neighbors.contains(&memory.memory_id) {
                    0.2
                } else {
                    0.0
                },
                status: match memory.status.as_str() {
                    "active" => 0.1,
                    "candidate" => -0.15,
                    "stale" => -0.35,
                    _ => 0.0,
                },
                contradiction: if contradiction_count > 0 { -0.25 } else { 0.0 },
            };
            let score = reasons.text
                + reasons.authority
                + reasons.confidence
                + reasons.freshness
                + reasons.importance
                + reasons.salience
                + reasons.pin
                + reasons.same_scope
                + reasons.actor
                + reasons.graph_proximity
                + reasons.status
                + reasons.contradiction;
            hits.push(MemoryRecallHit {
                memory,
                score,
                reasons,
            });
        }
        hits.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.memory.memory_id.cmp(&right.memory.memory_id))
        });
        hits.truncate(limit.min(100));
        Ok(hits)
    }

    pub fn apply_memory_decay(&self, as_of: &str, actor_id: &str) -> io::Result<Vec<MemoryItem>> {
        self.apply_memory_decay_inner(as_of, actor_id, None)
    }

    pub fn apply_memory_decay_for_owner(
        &self,
        as_of: &str,
        actor_id: &str,
        owner_id: &str,
    ) -> io::Result<Vec<MemoryItem>> {
        if owner_id.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "owner-scoped decay requires an owner",
            ));
        }
        self.apply_memory_decay_inner(as_of, actor_id, Some(owner_id))
    }

    fn apply_memory_decay_inner(
        &self,
        as_of: &str,
        actor_id: &str,
        owner_id: Option<&str>,
    ) -> io::Result<Vec<MemoryItem>> {
        if as_of.trim().is_empty() || actor_id.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "decay requires an explicit as-of timestamp and actor",
            ));
        }
        parse_rfc3339_timestamp(as_of, "as_of")?;
        let mut connection = self.connection().map_err(database_error)?;
        let transaction = connection.transaction().map_err(database_error)?;
        let candidates = {
            let mut statement = transaction
                .prepare(
                    "SELECT memory_id, memory_type, authority, status, salience,
                            MAX(0.0, julianday(?1) - julianday(updated_at))
                     FROM memory_items
                     WHERE pinned = 0
                       AND status IN ('active', 'candidate', 'stale')
                       AND julianday(?1) > julianday(updated_at)
                       AND (?2 IS NULL OR owner_id = ?2)",
                )
                .map_err(database_error)?;
            statement
                .query_map(params![as_of, owner_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, f64>(4)?,
                        row.get::<_, f64>(5)?,
                    ))
                })
                .map_err(database_error)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(database_error)?
        };
        let mut changed_memories = Vec::new();
        for (memory_id, memory_type, authority, status, salience, age_days) in candidates {
            let type_rate = match memory_type.as_str() {
                "working" => 1.0,
                "episodic" => 0.3,
                "procedural" => 0.12,
                _ => 0.08,
            };
            let authority_factor = match authority.as_str() {
                "human_confirmed" => 0.2,
                "human_asserted" => 0.3,
                "sourced_observation" => 0.6,
                _ => 1.0,
            };
            let decay = (age_days / 365.25) * type_rate * authority_factor;
            let new_salience = (salience - decay).clamp(0.0, 1.0);
            let new_status = if status == "candidate" && new_salience < 0.2 {
                "stale"
            } else {
                status.as_str()
            };
            if (new_salience - salience).abs() < 0.000_001 && new_status == status {
                continue;
            }
            transaction
                .execute(
                    "UPDATE memory_items
                     SET revision = revision + 1, salience = ?1, status = ?2,
                         updated_at = ?3
                     WHERE memory_id = ?4",
                    params![new_salience, new_status, as_of, memory_id],
                )
                .map_err(database_error)?;
            let memory = read_memory_item(&transaction, &memory_id)
                .map_err(database_error)?
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "memory was not found"))?;
            let snapshot = serde_json::to_string(&memory).expect("memory serializes");
            transaction
                .execute(
                    "INSERT INTO memory_events(
                        memory_id, revision, event_type, actor_id, reason, snapshot_json
                     ) VALUES (?1, ?2, 'decayed', ?3, 'time-based salience maintenance', ?4)",
                    params![memory_id, memory.revision, actor_id, snapshot],
                )
                .map_err(database_error)?;
            changed_memories.push(memory);
        }
        transaction.commit().map_err(database_error)?;
        Ok(changed_memories)
    }

    pub fn reinforce_memory(
        &self,
        input: MemoryReinforcementInput,
    ) -> io::Result<MemoryReinforcementResult> {
        if input.memory_id.trim().is_empty()
            || input.evidence_id.trim().is_empty()
            || !matches!(
                input.evidence_type.as_str(),
                "direct_user_feedback"
                    | "sourced_confirmation"
                    | "successful_use"
                    | "agent_observation"
            )
            || input.actor_id.trim().is_empty()
            || input.provenance.trim().is_empty()
            || input.reason.trim().is_empty()
            || !input.strength.is_finite()
            || !(0.0 < input.strength && input.strength <= 1.0)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "reinforcement requires a memory, unique evidence, supported type, actor, provenance, reason, and strength in (0, 1]",
            ));
        }
        let mut connection = self.connection().map_err(database_error)?;
        let transaction = connection.transaction().map_err(database_error)?;
        let current = read_memory_item(&transaction, &input.memory_id)
            .map_err(database_error)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "memory was not found"))?;
        if matches!(current.status.as_str(), "archived" | "superseded") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "archived or superseded memory cannot be reinforced",
            ));
        }
        let inserted = transaction
            .execute(
                "INSERT OR IGNORE INTO memory_evidence(
                    evidence_id, memory_id, evidence_type, actor_id,
                    provenance, reason, strength
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    input.evidence_id,
                    input.memory_id,
                    input.evidence_type,
                    input.actor_id,
                    input.provenance,
                    input.reason,
                    input.strength,
                ],
            )
            .map_err(database_error)?;
        if inserted == 0 {
            transaction.commit().map_err(database_error)?;
            return Ok(MemoryReinforcementResult {
                memory: current,
                evidence_id: input.evidence_id,
                applied: false,
                salience_delta: 0.0,
            });
        }
        let salience_delta = input.strength * 0.2;
        let new_salience = (current.salience + salience_delta).clamp(0.0, 1.0);
        let changed = transaction
            .execute(
                "UPDATE memory_items
                 SET revision = revision + 1, salience = ?1, updated_at = CURRENT_TIMESTAMP
                 WHERE memory_id = ?2 AND revision = ?3",
                params![new_salience, input.memory_id, current.revision],
            )
            .map_err(database_error)?;
        if changed != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "memory changed while reinforcement was being applied",
            ));
        }
        let memory = read_memory_item(&transaction, &input.memory_id)
            .map_err(database_error)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "memory was not found"))?;
        let snapshot = serde_json::json!({
            "memory": memory,
            "evidence_id": input.evidence_id,
            "evidence_type": input.evidence_type,
            "provenance": input.provenance,
            "strength": input.strength,
            "salience_delta": salience_delta,
        });
        transaction
            .execute(
                "INSERT INTO memory_events(
                    memory_id, revision, event_type, actor_id, reason, snapshot_json
                 ) VALUES (?1, ?2, 'reinforced', ?3, ?4, ?5)",
                params![
                    input.memory_id,
                    memory.revision,
                    input.actor_id,
                    input.reason,
                    snapshot.to_string(),
                ],
            )
            .map_err(database_error)?;
        transaction.commit().map_err(database_error)?;
        Ok(MemoryReinforcementResult {
            memory,
            evidence_id: input.evidence_id,
            applied: true,
            salience_delta,
        })
    }

    pub fn archive_memory(
        &self,
        memory_id: &str,
        actor_id: &str,
        reason: &str,
    ) -> io::Result<MemoryItem> {
        if memory_id.trim().is_empty() || actor_id.trim().is_empty() || reason.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "archive requires a memory, actor, and reason",
            ));
        }
        let mut connection = self.connection().map_err(database_error)?;
        let transaction = connection.transaction().map_err(database_error)?;
        let current = read_memory_item(&transaction, memory_id)
            .map_err(database_error)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "memory was not found"))?;
        let protected = current.pinned
            || matches!(
                current.authority.as_str(),
                "human_asserted" | "human_confirmed"
            );
        if protected && !actor_id.starts_with("user:") {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "pinned or human-authority memory requires a user actor to archive",
            ));
        }
        if matches!(current.status.as_str(), "archived" | "superseded") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "memory is already outside the active lifecycle",
            ));
        }
        let changed = transaction
            .execute(
                "UPDATE memory_items
                 SET revision = revision + 1,
                     status = 'archived',
                     updated_at = CURRENT_TIMESTAMP
                 WHERE memory_id = ?1 AND revision = ?2
                   AND status IN ('active', 'candidate', 'stale')",
                params![memory_id, current.revision],
            )
            .map_err(database_error)?;
        if changed != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "memory changed while archive was being applied",
            ));
        }
        let memory = read_memory_item(&transaction, memory_id)
            .map_err(database_error)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "memory was not found"))?;
        let snapshot = serde_json::to_string(&memory).expect("memory serializes");
        transaction
            .execute(
                "INSERT INTO memory_events(
                    memory_id, revision, event_type, actor_id, reason, snapshot_json
                 ) VALUES (?1, ?2, 'archived', ?3, ?4, ?5)",
                params![memory_id, memory.revision, actor_id, reason, snapshot],
            )
            .map_err(database_error)?;
        transaction.commit().map_err(database_error)?;
        Ok(memory)
    }

    pub fn record_memory_relation(
        &self,
        source_memory_id: &str,
        target_memory_id: &str,
        relation: &str,
        explanation: &str,
        created_by: &str,
    ) -> io::Result<()> {
        if source_memory_id == target_memory_id
            || !matches!(
                relation,
                "supports" | "contradicts" | "supersedes" | "derived_from" | "about" | "used_in"
            )
            || explanation.trim().is_empty()
            || created_by.trim().is_empty()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a typed relation between two distinct memories needs an explanation and actor",
            ));
        }
        let mut connection = self.connection().map_err(database_error)?;
        let transaction = connection.transaction().map_err(database_error)?;
        let source = read_memory_item(&transaction, source_memory_id)
            .map_err(database_error)?
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "source memory was not found")
            })?;
        let target = read_memory_item(&transaction, target_memory_id)
            .map_err(database_error)?
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "target memory was not found")
            })?;
        transaction
            .execute(
                "INSERT INTO memory_relations(
                    source_memory_id, target_memory_id, relation, explanation, created_by
                 ) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    source_memory_id,
                    target_memory_id,
                    relation,
                    explanation,
                    created_by
                ],
            )
            .map_err(database_error)?;
        if relation == "supersedes" {
            let changed = transaction
                .execute(
                    "UPDATE memory_items
                     SET revision = revision + 1,
                         status = 'superseded',
                         updated_at = CURRENT_TIMESTAMP
                     WHERE memory_id = ?1 AND revision = ?2
                       AND status NOT IN ('archived', 'superseded')",
                    params![target_memory_id, target.revision],
                )
                .map_err(database_error)?;
            if changed != 1 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "target memory cannot be superseded in its current revision or lifecycle",
                ));
            }
            let superseded = read_memory_item(&transaction, target_memory_id)
                .map_err(database_error)?
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, "target memory was not found")
                })?;
            let lifecycle_snapshot = serde_json::json!({
                "memory": superseded,
                "superseded_by": source_memory_id,
                "explanation": explanation,
            });
            transaction
                .execute(
                    "INSERT INTO memory_events(
                        memory_id, revision, event_type, actor_id, reason, snapshot_json
                     ) VALUES (?1, ?2, 'superseded', ?3, ?4, ?5)",
                    params![
                        target_memory_id,
                        superseded.revision,
                        created_by,
                        explanation,
                        lifecycle_snapshot.to_string(),
                    ],
                )
                .map_err(database_error)?;
        }
        let snapshot = serde_json::json!({
            "source_memory_id": source_memory_id,
            "target_memory_id": target_memory_id,
            "relation": relation,
            "explanation": explanation,
        });
        transaction
            .execute(
                "INSERT INTO memory_events(
                    memory_id, revision, event_type, actor_id, reason, snapshot_json
                 ) VALUES (?1, ?2, 'relation_recorded', ?3, ?4, ?5)",
                params![
                    source_memory_id,
                    source.revision,
                    created_by,
                    explanation,
                    snapshot.to_string()
                ],
            )
            .map_err(database_error)?;
        transaction.commit().map_err(database_error)?;
        Ok(())
    }

    pub fn propose_memory_promotion(
        &self,
        memory_id: &str,
        proposed_by: &str,
        reason: &str,
    ) -> io::Result<MemoryPromotionProposal> {
        if memory_id.trim().is_empty() || proposed_by.trim().is_empty() || reason.trim().is_empty()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "memory, proposing actor, and reason are required",
            ));
        }
        let mut connection = self.connection().map_err(database_error)?;
        let transaction = connection.transaction().map_err(database_error)?;
        let (revision, status): (i64, String) = transaction
            .query_row(
                "SELECT revision, status FROM memory_items WHERE memory_id = ?1",
                [memory_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(database_error)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "memory was not found"))?;
        if status != "candidate" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "only candidate memories can be promoted",
            ));
        }
        let proposal_id: String = transaction
            .query_row("SELECT 'mprop_' || lower(hex(randomblob(16)))", [], |row| {
                row.get(0)
            })
            .map_err(database_error)?;
        let proposal = MemoryPromotionProposal {
            proposal_id,
            memory_id: memory_id.to_owned(),
            expected_revision: revision,
            proposed_by: proposed_by.to_owned(),
            reason: reason.to_owned(),
            status: "pending".to_owned(),
        };
        transaction
            .execute(
                "INSERT INTO memory_proposals(
                    proposal_id, memory_id, expected_revision, proposed_authority,
                    proposed_status, proposed_by, reason, status
                 ) VALUES (?1, ?2, ?3, 'human_confirmed', 'active', ?4, ?5, 'pending')",
                params![
                    proposal.proposal_id,
                    proposal.memory_id,
                    proposal.expected_revision,
                    proposal.proposed_by,
                    proposal.reason,
                ],
            )
            .map_err(database_error)?;
        let snapshot = serde_json::to_string(&proposal).expect("proposal serializes");
        transaction
            .execute(
                "INSERT INTO memory_events(
                    memory_id, revision, event_type, actor_id, reason, snapshot_json
                 ) VALUES (?1, ?2, 'promotion_proposed', ?3, ?4, ?5)",
                params![memory_id, revision, proposed_by, reason, snapshot],
            )
            .map_err(database_error)?;
        transaction.commit().map_err(database_error)?;
        Ok(proposal)
    }

    pub fn apply_memory_promotion(
        &self,
        proposal_id: &str,
        confirm: bool,
        confirmed_by: &str,
    ) -> io::Result<MemoryItem> {
        if !confirm || !confirmed_by.starts_with("user:") {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "explicit confirmation by a user actor is required",
            ));
        }
        let mut connection = self.connection().map_err(database_error)?;
        let transaction = connection.transaction().map_err(database_error)?;
        let (memory_id, expected_revision, status): (String, i64, String) = transaction
            .query_row(
                "SELECT memory_id, expected_revision, status
                 FROM memory_proposals WHERE proposal_id = ?1",
                [proposal_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(database_error)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "proposal was not found"))?;
        if status != "pending" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "proposal is no longer pending",
            ));
        }
        let changed = transaction
            .execute(
                "UPDATE memory_items
                 SET revision = revision + 1,
                     authority = 'human_confirmed',
                     status = 'active',
                     confirmed_by = ?1,
                     updated_at = CURRENT_TIMESTAMP
                 WHERE memory_id = ?2 AND revision = ?3 AND status = 'candidate'",
                params![confirmed_by, memory_id, expected_revision],
            )
            .map_err(database_error)?;
        if changed != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "memory revision changed after proposal creation",
            ));
        }
        let memory = read_memory_item(&transaction, &memory_id)
            .map_err(database_error)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "memory was not found"))?;
        let snapshot = serde_json::to_string(&memory).expect("memory serializes");
        transaction
            .execute(
                "INSERT INTO memory_events(
                    memory_id, revision, event_type, actor_id, reason, snapshot_json
                 ) VALUES (?1, ?2, 'promoted', ?3, 'explicit human confirmation', ?4)",
                params![memory_id, memory.revision, confirmed_by, snapshot],
            )
            .map_err(database_error)?;
        transaction
            .execute(
                "UPDATE memory_proposals
                 SET status = 'applied', applied_at = CURRENT_TIMESTAMP
                 WHERE proposal_id = ?1",
                [proposal_id],
            )
            .map_err(database_error)?;
        transaction.commit().map_err(database_error)?;
        Ok(memory)
    }

    pub fn memory_owned_by(&self, memory_id: &str, owner_id: &str) -> io::Result<bool> {
        if memory_id.trim().is_empty() || owner_id.trim().is_empty() {
            return Ok(false);
        }
        let connection = self.connection().map_err(database_error)?;
        connection
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM memory_items WHERE memory_id = ?1 AND owner_id = ?2
                 )",
                params![memory_id, owner_id],
                |row| row.get(0),
            )
            .map_err(database_error)
    }

    pub fn promotion_owned_by(&self, proposal_id: &str, owner_id: &str) -> io::Result<bool> {
        if proposal_id.trim().is_empty() || owner_id.trim().is_empty() {
            return Ok(false);
        }
        let connection = self.connection().map_err(database_error)?;
        connection
            .query_row(
                "SELECT EXISTS(
                    SELECT 1
                    FROM memory_proposals p
                    JOIN memory_items m ON m.memory_id = p.memory_id
                    WHERE p.proposal_id = ?1 AND m.owner_id = ?2
                 )",
                params![proposal_id, owner_id],
                |row| row.get(0),
            )
            .map_err(database_error)
    }

    pub fn memory_checkpoint(&self, memory_id: &str) -> io::Result<String> {
        let connection = self.connection().map_err(database_error)?;
        let memory = connection
            .query_row(
                "SELECT title, body, context, why_it_matters, origin_actor, captured_by, provenance
                 FROM memory_items WHERE memory_id = ?1",
                [memory_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, Option<String>>(6)?,
                    ))
                },
            )
            .optional()
            .map_err(database_error)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "memory was not found"))?;
        let (title, body, context, why_it_matters, origin_actor, captured_by, provenance) = memory;
        let mut markdown = format!("# {}\n\n{}\n", title.trim(), body.trim());
        if let Some(context) = context.filter(|value| !value.trim().is_empty()) {
            markdown.push_str(&format!("\n## Bağlam\n\n{}\n", context.trim()));
        }
        if let Some(why) = why_it_matters.filter(|value| !value.trim().is_empty()) {
            markdown.push_str(&format!("\n## Neden önemli?\n\n{}\n", why.trim()));
        }
        markdown.push_str(&format!(
            "\n## Kaynak ve oluşum\n\nBu fikir {} tarafından ifade edildi ve {} tarafından kayda dönüştürüldü.\n",
            actor_display_name(&origin_actor),
            actor_display_name(&captured_by)
        ));
        if let Some(provenance) = provenance.filter(|value| !value.trim().is_empty()) {
            markdown.push_str(&format!(
                "\nKaynak: {}.\n",
                provenance_display_name(&provenance)
            ));
        }
        Ok(markdown)
    }

    pub fn import_markdown(&self, source: impl AsRef<Path>) -> io::Result<ImportResult> {
        let source = source.as_ref().canonicalize()?;
        let mut paths = Vec::new();
        collect_markdown(&source, &mut paths)?;
        paths.sort();

        let mut notes = Vec::new();
        let mut metadata_by_path = BTreeMap::new();
        let mut titles = BTreeMap::new();
        for path in paths {
            let relative = relative_path(&source, &path)?;
            let content = fs::read_to_string(&path)?;
            let title = h1(&content).unwrap_or_else(|| relative.trim_end_matches(".md").to_owned());
            let metadata = frontmatter(&content)?;
            titles.insert(title.clone(), relative.clone());
            metadata_by_path.insert(relative.clone(), metadata);
            notes.push((relative, title, links(&content), content));
        }

        let mut connection = self.connection().map_err(database_error)?;
        let transaction = connection.transaction().map_err(database_error)?;
        transaction
            .execute("DELETE FROM node_search", [])
            .map_err(database_error)?;
        transaction
            .execute("DELETE FROM edges", [])
            .map_err(database_error)?;
        transaction
            .execute("DELETE FROM unresolved_links", [])
            .map_err(database_error)?;
        transaction
            .execute("DELETE FROM node_aliases", [])
            .map_err(database_error)?;
        transaction
            .execute("DELETE FROM node_tags", [])
            .map_err(database_error)?;
        transaction
            .execute("DELETE FROM node_provenance", [])
            .map_err(database_error)?;
        transaction
            .execute("DELETE FROM node_headings", [])
            .map_err(database_error)?;
        transaction
            .execute("DELETE FROM node_metadata", [])
            .map_err(database_error)?;
        transaction
            .execute("DELETE FROM nodes", [])
            .map_err(database_error)?;
        for (path, title, _, content) in &notes {
            let metadata = metadata_by_path
                .get(path)
                .expect("metadata is captured with every imported note");
            let canonical_id = metadata
                .brain_id
                .clone()
                .unwrap_or_else(|| format!("path:{path}"));
            transaction
                .execute(
                    "INSERT OR IGNORE INTO canonical_nodes(id, declared_brain_id) VALUES (?1, ?2)",
                    params![canonical_id, metadata.brain_id],
                )
                .map_err(database_error)?;
            transaction
                .execute(
                    "INSERT INTO source_documents(source_path, canonical_node_id) VALUES (?1, ?2)
                     ON CONFLICT(source_path) DO UPDATE SET canonical_node_id = excluded.canonical_node_id",
                    params![path, canonical_id],
                )
                .map_err(database_error)?;
            for alias in &metadata.aliases {
                transaction
                    .execute(
                        "INSERT INTO node_aliases(source_path, alias) VALUES (?1, ?2)",
                        params![path, alias],
                    )
                    .map_err(database_error)?;
            }
            for tag in &metadata.tags {
                transaction
                    .execute(
                        "INSERT INTO node_tags(source_path, tag) VALUES (?1, ?2)",
                        params![path, tag],
                    )
                    .map_err(database_error)?;
            }
            if metadata.provenance.is_some() || metadata.confidence.is_some() {
                transaction
                    .execute(
                        "INSERT INTO node_provenance(source_path, provenance, confidence) VALUES (?1, ?2, ?3)",
                        params![path, metadata.provenance, metadata.confidence],
                    )
                    .map_err(database_error)?;
            }
            for (position, (level, heading)) in markdown_headings(content).iter().enumerate() {
                transaction
                    .execute(
                        "INSERT INTO node_headings(source_path, position, level, heading) VALUES (?1, ?2, ?3, ?4)",
                        params![path, position, level, heading],
                    )
                    .map_err(database_error)?;
            }
            transaction
                .execute(
                    "INSERT INTO nodes(path, title) VALUES (?1, ?2)",
                    params![path, title],
                )
                .map_err(database_error)?;
            transaction
                .execute(
                    "INSERT INTO node_metadata(path, aliases_json, tags_json, updated) VALUES (?1, ?2, ?3, ?4)",
                    params![
                        path,
                        serde_json::to_string(&metadata.aliases).expect("metadata aliases serialize"),
                        serde_json::to_string(&metadata.tags).expect("metadata tags serialize"),
                        metadata.updated,
                    ],
                )
                .map_err(database_error)?;
            transaction
                .execute(
                    "INSERT INTO node_search(path, title, content) VALUES (?1, ?2, ?3)",
                    params![path, title, content],
                )
                .map_err(database_error)?;
        }
        let mut resolved_edges = 0;
        for (source_path, _, targets, _) in &notes {
            for target in targets {
                let resolved = resolve_target(target, &titles, &notes);
                if let Some(target_path) = resolved {
                    transaction
                        .execute(
                            "INSERT OR IGNORE INTO edges(source_path, target_path) VALUES (?1, ?2)",
                            params![source_path, target_path],
                        )
                        .map_err(database_error)?;
                    resolved_edges += 1;
                } else {
                    transaction
                        .execute(
                            "INSERT OR IGNORE INTO unresolved_links(source_path, target_reference) VALUES (?1, ?2)",
                            params![source_path, target],
                        )
                        .map_err(database_error)?;
                }
            }
        }
        transaction.commit().map_err(database_error)?;
        Ok(ImportResult {
            nodes: notes.len(),
            resolved_edges,
        })
    }

    pub fn canonical_id_for_path(&self, path: &str) -> io::Result<Option<String>> {
        let connection = self.connection().map_err(database_error)?;
        connection
            .query_row(
                "SELECT canonical_node_id FROM source_documents WHERE source_path = ?1",
                params![path],
                |row| row.get(0),
            )
            .optional()
            .map_err(database_error)
    }

    pub fn search(&self, query: &str, limit: usize) -> io::Result<Vec<NativeSearchResult>> {
        let Some(query) = fts_literal_query(query) else {
            return Ok(Vec::new());
        };
        let limit = i64::try_from(limit.clamp(1, 50))
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        let connection = self.connection().map_err(database_error)?;
        let mut statement = connection
            .prepare(
                "SELECT path, title FROM node_search
                 WHERE node_search MATCH ?1
                 ORDER BY bm25(node_search)
                 LIMIT ?2",
            )
            .map_err(database_error)?;
        statement
            .query_map(params![query, limit], |row| {
                Ok(NativeSearchResult {
                    path: row.get(0)?,
                    title: row.get(1)?,
                })
            })
            .map_err(database_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)
    }

    pub fn snapshot(&self) -> io::Result<GraphSnapshot> {
        let connection = self.connection().map_err(database_error)?;
        let mut nodes_statement = connection
            .prepare(
                "SELECT source_documents.canonical_node_id, nodes.path, nodes.title,
                        COALESCE(node_metadata.aliases_json, '[]'),
                        COALESCE(node_metadata.tags_json, '[]'),
                        node_metadata.updated,
                        node_provenance.provenance,
                        node_provenance.confidence
                 FROM nodes
                 JOIN source_documents ON source_documents.source_path = nodes.path
                 LEFT JOIN node_metadata ON node_metadata.path = nodes.path
                 LEFT JOIN node_provenance ON node_provenance.source_path = nodes.path
                 ORDER BY nodes.path",
            )
            .map_err(database_error)?;
        let raw_nodes = nodes_statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<f64>>(7)?,
                ))
            })
            .map_err(database_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)?;
        let nodes = raw_nodes
            .into_iter()
            .map(
                |(brain_id, path, title, aliases, tags, updated, provenance, confidence)| {
                    Ok(NativeNode {
                        brain_id,
                        path,
                        title,
                        aliases: serde_json::from_str(&aliases)
                            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
                        tags: serde_json::from_str(&tags)
                            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
                        updated,
                        provenance,
                        confidence,
                    })
                },
            )
            .collect::<io::Result<Vec<_>>>()?;
        let mut edges_statement = connection
            .prepare("SELECT source_path, target_path FROM edges ORDER BY source_path, target_path")
            .map_err(database_error)?;
        let edges = edges_statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(database_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)?;
        let unresolved_links = connection
            .prepare(
                "SELECT source_path, target_reference FROM unresolved_links ORDER BY source_path, target_reference",
            )
            .map_err(database_error)?
            .query_map([], |row| {
                Ok(NativeUnresolvedLink {
                    source_path: row.get(0)?,
                    target_reference: row.get(1)?,
                })
            })
            .map_err(database_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)?;
        Ok(GraphSnapshot {
            nodes,
            edges,
            unresolved_links,
        })
    }

    pub fn neighbors(&self, path: &str) -> io::Result<NativeNeighbors> {
        let connection = self.connection().map_err(database_error)?;
        let inbound = query_paths(
            &connection,
            "SELECT source_path FROM edges WHERE target_path = ?1 ORDER BY source_path",
            path,
        )?;
        let outbound = query_paths(
            &connection,
            "SELECT target_path FROM edges WHERE source_path = ?1 ORDER BY target_path",
            path,
        )?;
        Ok(NativeNeighbors { inbound, outbound })
    }

    fn connection(&self) -> rusqlite::Result<Connection> {
        let mut connection = Connection::open(&self.database_path)?;
        connection.busy_timeout(std::time::Duration::from_secs(5))?;
        migrate(&mut connection)?;
        Ok(connection)
    }
    pub fn propose_layout(
        &self,
        profile_id: &str,
        dimension: i64,
        expected_revision: i64,
        positions: Vec<LayoutPosition>,
    ) -> io::Result<LayoutProposal> {
        validate_layout(profile_id, dimension, &positions)?;
        let connection = self.connection().map_err(database_error)?;
        for position in &positions {
            let exists = connection
                .query_row(
                    "SELECT 1 FROM canonical_nodes WHERE id = ?1",
                    params![position.brain_id],
                    |_| Ok(()),
                )
                .optional()
                .map_err(database_error)?
                .is_some();
            if !exists {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unknown canonical brain_id: {}", position.brain_id),
                ));
            }
        }
        let id = format!(
            "layout-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(io::Error::other)?
                .as_nanos()
        );
        let positions_json = serde_json::to_string(&positions)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        connection
            .execute(
                "INSERT INTO layout_proposals(id, profile_id, dimension, expected_revision, positions_json) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, profile_id, dimension, expected_revision, positions_json],
            )
            .map_err(database_error)?;
        Ok(LayoutProposal {
            id,
            profile_id: profile_id.to_owned(),
            dimension,
            expected_revision,
            positions,
        })
    }

    pub fn apply_layout_proposal(
        &self,
        proposal_id: &str,
        confirm: bool,
    ) -> io::Result<LayoutProfileSnapshot> {
        if !confirm {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "explicit confirmation is required",
            ));
        }
        let mut connection = self.connection().map_err(database_error)?;
        let transaction = connection.transaction().map_err(database_error)?;
        let proposal = transaction
            .query_row(
                "SELECT profile_id, dimension, expected_revision, positions_json FROM layout_proposals WHERE id = ?1 AND status = 'pending'",
                params![proposal_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(database_error)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "pending proposal not found"))?;
        let (profile_id, dimension, expected_revision, positions_json) = proposal;
        let positions: Vec<LayoutPosition> = serde_json::from_str(&positions_json)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let current_revision = transaction
            .query_row(
                "SELECT revision FROM layout_profiles WHERE profile_id = ?1 AND dimension = ?2",
                params![profile_id, dimension],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(database_error)?
            .unwrap_or(0);
        if current_revision != expected_revision {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "stale layout revision: expected {expected_revision}, current {current_revision}"
                ),
            ));
        }
        transaction
            .execute(
                "INSERT INTO layout_profiles(profile_id, dimension, revision) VALUES (?1, ?2, 0) ON CONFLICT(profile_id, dimension) DO NOTHING",
                params![profile_id, dimension],
            )
            .map_err(database_error)?;
        let next_revision = current_revision + 1;
        let updated = transaction
            .execute(
                "UPDATE layout_profiles SET revision = ?3, updated_at = CURRENT_TIMESTAMP WHERE profile_id = ?1 AND dimension = ?2 AND revision = ?4",
                params![profile_id, dimension, next_revision, current_revision],
            )
            .map_err(database_error)?;
        if updated != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "layout revision changed during apply",
            ));
        }
        transaction
            .execute(
                "DELETE FROM node_layouts WHERE profile_id = ?1 AND dimension = ?2",
                params![profile_id, dimension],
            )
            .map_err(database_error)?;
        for position in &positions {
            transaction
                .execute(
                    "INSERT INTO node_layouts(profile_id, dimension, canonical_node_id, x, y, z, pinned) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        profile_id,
                        dimension,
                        position.brain_id,
                        position.x,
                        position.y,
                        position.z,
                        position.pinned,
                    ],
                )
                .map_err(database_error)?;
        }
        transaction
            .execute(
                "UPDATE layout_proposals SET status = 'applied' WHERE id = ?1",
                params![proposal_id],
            )
            .map_err(database_error)?;
        transaction
            .execute(
                "INSERT INTO layout_audit(proposal_id, profile_id, dimension, revision, node_count) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![proposal_id, profile_id, dimension, next_revision, positions.len()],
            )
            .map_err(database_error)?;
        transaction.commit().map_err(database_error)?;
        self.layout_profile(&profile_id, dimension)
    }

    pub fn layout_profile(
        &self,
        profile_id: &str,
        dimension: i64,
    ) -> io::Result<LayoutProfileSnapshot> {
        validate_layout(profile_id, dimension, &[])?;
        let connection = self.connection().map_err(database_error)?;
        let revision = connection
            .query_row(
                "SELECT revision FROM layout_profiles WHERE profile_id = ?1 AND dimension = ?2",
                params![profile_id, dimension],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(database_error)?
            .unwrap_or(0);
        let mut statement = connection
            .prepare(
                "SELECT canonical_node_id, x, y, z, pinned FROM node_layouts WHERE profile_id = ?1 AND dimension = ?2 ORDER BY canonical_node_id",
            )
            .map_err(database_error)?;
        let positions = statement
            .query_map(params![profile_id, dimension], |row| {
                Ok(LayoutPosition {
                    brain_id: row.get(0)?,
                    x: row.get(1)?,
                    y: row.get(2)?,
                    z: row.get(3)?,
                    pinned: row.get(4)?,
                })
            })
            .map_err(database_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)?;
        Ok(LayoutProfileSnapshot {
            profile_id: profile_id.to_owned(),
            dimension,
            revision,
            positions,
        })
    }

    pub fn layout_timeline(&self, limit: usize) -> io::Result<Vec<LayoutAuditEntry>> {
        let connection = self.connection().map_err(database_error)?;
        let mut statement = connection
            .prepare(
                "SELECT revision, profile_id, dimension, node_count, created_at FROM layout_audit ORDER BY id DESC LIMIT ?1",
            )
            .map_err(database_error)?;
        statement
            .query_map(
                params![i64::try_from(limit.clamp(1, 100)).unwrap_or(100)],
                |row| {
                    Ok(LayoutAuditEntry {
                        revision: row.get(0)?,
                        profile_id: row.get(1)?,
                        dimension: row.get(2)?,
                        node_count: row.get::<_, i64>(3)? as usize,
                        created_at: row.get(4)?,
                    })
                },
            )
            .map_err(database_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)
    }

    pub fn layout_checkpoint(&self, profile_id: &str, dimension: i64) -> io::Result<String> {
        let profile = self.layout_profile(profile_id, dimension)?;
        let mut output = format!(
            "---\ntype: brain-layout-checkpoint\nprofile: {}\ndimension: {}\nrevision: {}\n---\n\n# Brain Layout Checkpoint\n\n",
            profile.profile_id, profile.dimension, profile.revision
        );
        for position in profile.positions {
            output.push_str(&format!(
                "- `{}`: x={}, y={}, z={}, pinned={}\n",
                position.brain_id, position.x, position.y, position.z, position.pinned
            ));
        }
        Ok(output)
    }
}

fn read_memory_item(
    connection: &Connection,
    memory_id: &str,
) -> rusqlite::Result<Option<MemoryItem>> {
    connection
        .query_row(
            "SELECT
                memory_id, revision, memory_type, authority, origin_actor, captured_by,
                interpreted_by, confirmed_by, owner_id, scope, title, body, context,
                why_it_matters, status, provenance, confidence, freshness_at, importance,
                salience, pinned, expires_at
             FROM memory_items WHERE memory_id = ?1",
            [memory_id],
            |row| {
                Ok(MemoryItem {
                    memory_id: row.get(0)?,
                    revision: row.get(1)?,
                    memory_type: row.get(2)?,
                    authority: row.get(3)?,
                    origin_actor: row.get(4)?,
                    captured_by: row.get(5)?,
                    interpreted_by: row.get(6)?,
                    confirmed_by: row.get(7)?,
                    owner_id: row.get(8)?,
                    scope: row.get(9)?,
                    title: row.get(10)?,
                    body: row.get(11)?,
                    context: row.get(12)?,
                    why_it_matters: row.get(13)?,
                    status: row.get(14)?,
                    provenance: row.get(15)?,
                    confidence: row.get(16)?,
                    freshness_at: row.get(17)?,
                    importance: row.get(18)?,
                    salience: row.get(19)?,
                    pinned: row.get(20)?,
                    expires_at: row.get(21)?,
                })
            },
        )
        .optional()
}

fn actor_display_name(actor_id: &str) -> String {
    match actor_id {
        "agent:hermes" => "Hermes".to_owned(),
        "agent:opencode" => "OpenCode".to_owned(),
        _ => actor_id
            .split_once(':')
            .map_or(actor_id, |(_, name)| name)
            .replace(['-', '_'], " "),
    }
}

fn provenance_display_name(provenance: &str) -> String {
    match provenance {
        "direct-user-statement" => "kullanıcıyla yapılan doğrudan görüşme".to_owned(),
        "repository-observation" => "doğrudan depo gözlemi".to_owned(),
        _ => provenance.replace(['-', '_'], " "),
    }
}

fn parse_rfc3339_timestamp(value: &str, field: &str) -> io::Result<OffsetDateTime> {
    OffsetDateTime::parse(value, &Rfc3339).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{field} must be a valid RFC3339 timestamp: {error}"),
        )
    })
}

fn validate_memory_capture(input: &MemoryCapture) -> io::Result<()> {
    if input.authority == "human_confirmed" || input.confirmed_by.is_some() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "human confirmation cannot be supplied during capture",
        ));
    }
    let memory_type_valid = matches!(
        input.memory_type.as_str(),
        "working" | "episodic" | "semantic" | "procedural"
    );
    let authority_valid = matches!(
        input.authority.as_str(),
        "human_asserted" | "sourced_observation" | "agent_interpretation" | "working_candidate"
    );
    let required = [
        input.origin_actor.as_str(),
        input.captured_by.as_str(),
        input.owner_id.as_str(),
        input.scope.as_str(),
        input.title.as_str(),
        input.body.as_str(),
    ];
    if !memory_type_valid
        || !authority_valid
        || required.iter().any(|value| value.trim().is_empty())
        || input
            .confidence
            .is_some_and(|value| !value.is_finite() || !(0.0..=1.0).contains(&value))
        || !input.importance.is_finite()
        || !(0.0..=1.0).contains(&input.importance)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "memory type, authority, actors, readable content, and quality values must be valid",
        ));
    }
    if input.body.trim_start().starts_with('{')
        || input.body.contains("\"origin_actor\"")
        || input.body.contains("\"captured_by\"")
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "memory body must be human-readable prose, not machine metadata",
        ));
    }
    if matches!(
        input.authority.as_str(),
        "human_asserted" | "human_confirmed"
    ) && !input.origin_actor.starts_with("user:")
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "human authority requires a user origin actor",
        ));
    }
    if let Some(freshness_at) = input.freshness_at.as_deref() {
        let freshness = parse_rfc3339_timestamp(freshness_at, "freshness_at")?;
        if freshness > OffsetDateTime::now_utc() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "freshness_at cannot be in the future at capture time",
            ));
        }
    }
    if let Some(expires_at) = input.expires_at.as_deref() {
        let expiry = parse_rfc3339_timestamp(expires_at, "expires_at")?;
        if expiry <= OffsetDateTime::now_utc() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expires_at must be in the future at capture time",
            ));
        }
    }
    if input.memory_type == "working" && input.expires_at.is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "working memory requires an expiry",
        ));
    }
    Ok(())
}

fn validate_layout(
    profile_id: &str,
    dimension: i64,
    positions: &[LayoutPosition],
) -> io::Result<()> {
    if profile_id.trim().is_empty() || !matches!(dimension, 2 | 3) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "profile and dimension must be valid",
        ));
    }
    if positions.iter().any(|position| {
        position.brain_id.trim().is_empty()
            || !position.x.is_finite()
            || !position.y.is_finite()
            || !position.z.is_finite()
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "layout positions must be finite and identified",
        ));
    }
    Ok(())
}

const CURRENT_SCHEMA_VERSION: i64 = 10;

fn migrate(connection: &mut Connection) -> rusqlite::Result<()> {
    connection.pragma_update(None, "foreign_keys", "ON")?;
    let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version > CURRENT_SCHEMA_VERSION || (version != 0 && version < 8) {
        return Err(rusqlite::Error::InvalidQuery);
    }
    if version == CURRENT_SCHEMA_VERSION {
        return Ok(());
    }

    let transaction = connection.transaction()?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS nodes (
             path TEXT PRIMARY KEY NOT NULL,
             title TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS canonical_nodes (
             id TEXT PRIMARY KEY NOT NULL,
             declared_brain_id TEXT UNIQUE,
             created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE IF NOT EXISTS source_documents (
             source_path TEXT PRIMARY KEY NOT NULL,
             canonical_node_id TEXT NOT NULL REFERENCES canonical_nodes(id) ON DELETE RESTRICT
         );
         CREATE TABLE IF NOT EXISTS node_aliases (
             source_path TEXT NOT NULL REFERENCES source_documents(source_path) ON DELETE CASCADE,
             alias TEXT NOT NULL,
             PRIMARY KEY(source_path, alias)
         );
         CREATE TABLE IF NOT EXISTS node_tags (
             source_path TEXT NOT NULL REFERENCES source_documents(source_path) ON DELETE CASCADE,
             tag TEXT NOT NULL,
             PRIMARY KEY(source_path, tag)
         );
         CREATE TABLE IF NOT EXISTS node_provenance (
             source_path TEXT PRIMARY KEY NOT NULL REFERENCES source_documents(source_path) ON DELETE CASCADE,
             provenance TEXT,
             confidence REAL CHECK(confidence >= 0.0 AND confidence <= 1.0),
             CHECK(provenance IS NOT NULL OR confidence IS NOT NULL)
         );
         CREATE TABLE IF NOT EXISTS node_headings (
             source_path TEXT NOT NULL REFERENCES source_documents(source_path) ON DELETE CASCADE,
             position INTEGER NOT NULL,
             level INTEGER NOT NULL CHECK(level BETWEEN 1 AND 6),
             heading TEXT NOT NULL,
             PRIMARY KEY(source_path, position)
         );
         CREATE TABLE IF NOT EXISTS edges (
             source_path TEXT NOT NULL REFERENCES nodes(path) ON DELETE CASCADE,
             target_path TEXT NOT NULL REFERENCES nodes(path) ON DELETE CASCADE,
             PRIMARY KEY(source_path, target_path)
         );
         CREATE TABLE IF NOT EXISTS unresolved_links (
             source_path TEXT NOT NULL REFERENCES nodes(path) ON DELETE CASCADE,
             target_reference TEXT NOT NULL,
             PRIMARY KEY(source_path, target_reference)
         );
         CREATE TABLE IF NOT EXISTS layout_profiles (
             profile_id TEXT NOT NULL,
             dimension INTEGER NOT NULL CHECK(dimension IN (2, 3)),
             revision INTEGER NOT NULL DEFAULT 0,
             updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
             PRIMARY KEY(profile_id, dimension)
         );
         CREATE TABLE IF NOT EXISTS node_layouts (
             profile_id TEXT NOT NULL,
             dimension INTEGER NOT NULL,
             canonical_node_id TEXT NOT NULL REFERENCES canonical_nodes(id) ON DELETE CASCADE,
             x REAL NOT NULL,
             y REAL NOT NULL,
             z REAL NOT NULL DEFAULT 0,
             pinned INTEGER NOT NULL DEFAULT 0,
             PRIMARY KEY(profile_id, dimension, canonical_node_id),
             FOREIGN KEY(profile_id, dimension) REFERENCES layout_profiles(profile_id, dimension) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS layout_proposals (
             id TEXT PRIMARY KEY NOT NULL,
             profile_id TEXT NOT NULL,
             dimension INTEGER NOT NULL CHECK(dimension IN (2, 3)),
             expected_revision INTEGER NOT NULL,
             positions_json TEXT NOT NULL,
             status TEXT NOT NULL DEFAULT 'pending',
             created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE IF NOT EXISTS layout_audit (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             proposal_id TEXT NOT NULL,
             profile_id TEXT NOT NULL,
             dimension INTEGER NOT NULL,
             revision INTEGER NOT NULL,
             node_count INTEGER NOT NULL,
             created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE IF NOT EXISTS node_metadata (
             path TEXT PRIMARY KEY NOT NULL REFERENCES nodes(path) ON DELETE CASCADE,
             aliases_json TEXT NOT NULL,
             tags_json TEXT NOT NULL,
             updated TEXT
         );
         CREATE TABLE IF NOT EXISTS memory_items (
             memory_id TEXT PRIMARY KEY NOT NULL,
             revision INTEGER NOT NULL DEFAULT 1 CHECK(revision > 0),
             memory_type TEXT NOT NULL CHECK(memory_type IN ('working', 'episodic', 'semantic', 'procedural')),
             authority TEXT NOT NULL CHECK(authority IN ('human_asserted', 'human_confirmed', 'sourced_observation', 'agent_interpretation', 'working_candidate')),
             origin_actor TEXT NOT NULL,
             captured_by TEXT NOT NULL,
             interpreted_by TEXT,
             confirmed_by TEXT,
             owner_id TEXT NOT NULL,
             scope TEXT NOT NULL,
             title TEXT NOT NULL,
             body TEXT NOT NULL,
             context TEXT,
             why_it_matters TEXT,
             status TEXT NOT NULL DEFAULT 'active' CHECK(status IN ('candidate', 'active', 'stale', 'archived', 'superseded')),
             provenance TEXT,
             confidence REAL CHECK(confidence IS NULL OR confidence BETWEEN 0.0 AND 1.0),
             freshness_at TEXT,
             importance REAL NOT NULL DEFAULT 0.5 CHECK(importance BETWEEN 0.0 AND 1.0),
             salience REAL NOT NULL DEFAULT 0.5 CHECK(salience BETWEEN 0.0 AND 1.0),
             pinned INTEGER NOT NULL DEFAULT 0 CHECK(pinned IN (0, 1)),
             expires_at TEXT,
             created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
             updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE IF NOT EXISTS memory_events (
             event_id INTEGER PRIMARY KEY AUTOINCREMENT,
             memory_id TEXT NOT NULL REFERENCES memory_items(memory_id) ON DELETE RESTRICT,
             revision INTEGER NOT NULL,
             event_type TEXT NOT NULL,
             actor_id TEXT NOT NULL,
             reason TEXT,
             snapshot_json TEXT NOT NULL,
             created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
             );
             CREATE TABLE IF NOT EXISTS memory_relations (
             source_memory_id TEXT NOT NULL REFERENCES memory_items(memory_id) ON DELETE RESTRICT,
             target_memory_id TEXT NOT NULL REFERENCES memory_items(memory_id) ON DELETE RESTRICT,
             relation TEXT NOT NULL CHECK(relation IN ('supports', 'contradicts', 'supersedes', 'derived_from', 'about', 'used_in')),
             explanation TEXT NOT NULL,
             created_by TEXT NOT NULL,
             created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
             PRIMARY KEY(source_memory_id, target_memory_id, relation)
             );
             CREATE TABLE IF NOT EXISTS memory_proposals (
             proposal_id TEXT PRIMARY KEY,
             memory_id TEXT NOT NULL REFERENCES memory_items(memory_id) ON DELETE RESTRICT,
             expected_revision INTEGER NOT NULL,
             proposed_authority TEXT NOT NULL CHECK(proposed_authority = 'human_confirmed'),
             proposed_status TEXT NOT NULL CHECK(proposed_status = 'active'),
             proposed_by TEXT NOT NULL,
             reason TEXT NOT NULL,
             status TEXT NOT NULL CHECK(status IN ('pending', 'applied', 'rejected', 'stale')) DEFAULT 'pending',
             created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
             applied_at TEXT
             );
             CREATE TABLE IF NOT EXISTS memory_evidence (
             evidence_id TEXT PRIMARY KEY NOT NULL,
             memory_id TEXT NOT NULL REFERENCES memory_items(memory_id) ON DELETE RESTRICT,
             evidence_type TEXT NOT NULL CHECK(evidence_type IN (
                'direct_user_feedback', 'sourced_confirmation',
                'successful_use', 'agent_observation'
             )),
             actor_id TEXT NOT NULL,
             provenance TEXT NOT NULL,
             reason TEXT NOT NULL,
             strength REAL NOT NULL CHECK(strength > 0.0 AND strength <= 1.0),
             created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
             );
             CREATE VIRTUAL TABLE IF NOT EXISTS memory_search USING fts5(
             memory_id UNINDEXED,
             title,
             body,
             context,
             why_it_matters,
             tokenize='unicode61'
         );
         CREATE INDEX IF NOT EXISTS memory_scope_status_idx ON memory_items(scope, status);
         CREATE INDEX IF NOT EXISTS memory_events_memory_idx ON memory_events(memory_id, revision);
         CREATE INDEX IF NOT EXISTS memory_relations_target_idx ON memory_relations(target_memory_id, relation);
        CREATE INDEX IF NOT EXISTS memory_proposals_memory_idx ON memory_proposals(memory_id, status);
        CREATE INDEX IF NOT EXISTS memory_evidence_memory_idx ON memory_evidence(memory_id, created_at);
         CREATE INDEX IF NOT EXISTS edges_target_idx ON edges(target_path);
         CREATE VIRTUAL TABLE IF NOT EXISTS node_search USING fts5(
             path UNINDEXED,
             title,
             content,
             tokenize='unicode61'
         );",
    )?;
    let foreign_key_violations: i64 =
        transaction.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })?;
    if foreign_key_violations != 0 {
        return Err(rusqlite::Error::InvalidQuery);
    }
    transaction.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION)?;
    transaction.commit()
}

fn collect_markdown(directory: &Path, paths: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() || path.file_name().is_some_and(|name| name == ".obsidian") {
            continue;
        }
        if file_type.is_dir() {
            collect_markdown(&path, paths)?;
        } else if path.extension().is_some_and(|extension| extension == "md") {
            paths.push(path);
        }
    }
    Ok(())
}

fn relative_path(root: &Path, path: &Path) -> io::Result<String> {
    path.strip_prefix(root)
        .map(|relative| relative.to_string_lossy().replace('\\', "/"))
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))
}

fn frontmatter(content: &str) -> io::Result<NoteMetadata> {
    let mut lines = content.lines();
    if lines.next().map(str::trim) != Some("---") {
        return Ok(NoteMetadata::default());
    }
    let mut metadata = NoteMetadata::default();
    let mut active_list: Option<&str> = None;
    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" {
            break;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            match active_list {
                Some("aliases") => metadata.aliases.push(item.trim_matches('"').to_owned()),
                Some("tags") => metadata.tags.push(item.trim_matches('"').to_owned()),
                _ => {}
            }
            continue;
        }
        active_list = None;
        let Some((key, raw_value)) = trimmed.split_once(':') else {
            continue;
        };
        let value = raw_value.trim();
        match key.trim() {
            "aliases" | "tags" if value.starts_with('[') && value.ends_with(']') => {
                let values = value[1..value.len() - 1]
                    .split(',')
                    .map(|item| item.trim().trim_matches('"').to_owned())
                    .filter(|item| !item.is_empty())
                    .collect::<Vec<_>>();
                if key.trim() == "aliases" {
                    metadata.aliases = values;
                } else {
                    metadata.tags = values;
                }
            }
            "aliases" | "tags" if value.is_empty() => active_list = Some(key.trim()),
            "brain_id" if !value.is_empty() => {
                metadata.brain_id = Some(value.trim_matches('"').to_owned())
            }
            "provenance" if !value.is_empty() => {
                metadata.provenance = Some(value.trim_matches('"').to_owned())
            }
            "confidence" if !value.is_empty() => {
                let confidence = match value.to_lowercase().as_str() {
                    "yuksek" | "yüksek" | "high" => 0.9,
                    "orta" => 0.6,
                    "orta | yuksek" | "orta | yüksek" => 0.75,
                    "dusuk" | "düşük" | "low" => 0.3,
                    _ => value.parse::<f64>().map_err(|_| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            "confidence must be 0.0–1.0 or one of: dusuk, orta, yuksek",
                        )
                    })?,
                };
                if !(0.0..=1.0).contains(&confidence) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "confidence must be 0.0–1.0 or one of: dusuk, orta, yuksek",
                    ));
                }
                metadata.confidence = Some(confidence)
            }
            "updated" if !value.is_empty() => {
                metadata.updated = Some(value.trim_matches('"').to_owned())
            }
            _ => {}
        }
    }
    Ok(metadata)
}

fn markdown_headings(content: &str) -> Vec<(i64, String)> {
    content
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            let level = trimmed.bytes().take_while(|byte| *byte == b'#').count();
            (1..=6)
                .contains(&level)
                .then(|| trimmed[level..].trim())
                .filter(|heading| !heading.is_empty())
                .map(|heading| (level as i64, heading.to_owned()))
        })
        .collect()
}

fn h1(content: &str) -> Option<String> {
    content
        .lines()
        .find_map(|line| line.trim().strip_prefix("# ").map(str::to_owned))
}

fn links(content: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut remainder = content;
    while let Some(start) = remainder.find("[[") {
        let following = &remainder[start + 2..];
        let Some(end) = following.find("]]") else {
            break;
        };
        let target = following[..end]
            .split('|')
            .next()
            .unwrap_or_default()
            .split('#')
            .next()
            .unwrap_or_default()
            .trim();
        if !target.is_empty() {
            result.push(target.to_owned());
        }
        remainder = &following[end + 2..];
    }
    result
}

fn resolve_target(
    target: &str,
    titles: &BTreeMap<String, String>,
    notes: &[(String, String, Vec<String>, String)],
) -> Option<String> {
    let path = if target.ends_with(".md") {
        target.to_owned()
    } else {
        format!("{target}.md")
    };
    if notes.iter().any(|(note_path, _, _, _)| note_path == &path) {
        return Some(path);
    }
    titles.get(target).cloned()
}

fn fts_literal_query(input: &str) -> Option<String> {
    let terms = input
        .split(|character: char| !character.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .map(|term| format!("\"{}\"", term.replace('"', "\"\"")))
        .collect::<Vec<_>>();
    (!terms.is_empty()).then(|| terms.join(" AND "))
}

fn query_paths(connection: &Connection, query: &str, path: &str) -> io::Result<Vec<String>> {
    let mut statement = connection.prepare(query).map_err(database_error)?;
    let rows = statement
        .query_map(params![path], |row| row.get(0))
        .map_err(database_error)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(database_error)
}

fn validate_required_schema(connection: &Connection) -> io::Result<()> {
    const REQUIRED_COLUMNS: &[(&str, &[&str])] = &[
        ("canonical_nodes", &["id", "declared_brain_id"]),
        ("source_documents", &["source_path", "canonical_node_id"]),
        ("node_search", &["path", "title", "content"]),
        (
            "memory_items",
            &[
                "memory_id",
                "revision",
                "authority",
                "owner_id",
                "scope",
                "status",
                "expires_at",
            ],
        ),
        ("memory_events", &["event_id", "memory_id", "revision"]),
        (
            "memory_relations",
            &["source_memory_id", "target_memory_id", "relation"],
        ),
        (
            "memory_proposals",
            &["proposal_id", "memory_id", "expected_revision", "status"],
        ),
        (
            "memory_evidence",
            &["evidence_id", "memory_id", "evidence_type"],
        ),
        ("memory_search", &["memory_id", "title", "body"]),
    ];
    for (table, columns) in REQUIRED_COLUMNS {
        for column in *columns {
            let count: i64 = connection
                .query_row(
                    "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2",
                    params![table, column],
                    |row| row.get(0),
                )
                .map_err(database_error)?;
            if count != 1 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("native store schema is missing required column {table}.{column}"),
                ));
            }
        }
    }
    Ok(())
}

fn validate_memory_timestamps(connection: &Connection) -> io::Result<()> {
    let mut statement = connection
        .prepare("SELECT memory_id, freshness_at, expires_at FROM memory_items")
        .map_err(database_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })
        .map_err(database_error)?;
    for row in rows {
        let (memory_id, freshness_at, expires_at) = row.map_err(database_error)?;
        if let Some(value) = freshness_at.as_deref() {
            parse_rfc3339_timestamp(value, &format!("memory {memory_id} freshness_at"))
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
        }
        if let Some(value) = expires_at.as_deref() {
            parse_rfc3339_timestamp(value, &format!("memory {memory_id} expires_at"))
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
        }
    }
    Ok(())
}

fn validate_memory_search(connection: &Connection) -> io::Result<()> {
    let (missing, orphaned, duplicated, stale): (i64, i64, i64, i64) = connection
        .query_row(
            "SELECT
                (SELECT COUNT(*)
                 FROM memory_items m
                 LEFT JOIN memory_search s ON s.memory_id = m.memory_id
                 WHERE s.memory_id IS NULL),
                (SELECT COUNT(*)
                 FROM memory_search s
                 LEFT JOIN memory_items m ON m.memory_id = s.memory_id
                 WHERE m.memory_id IS NULL),
                (SELECT COUNT(*) FROM (
                    SELECT memory_id FROM memory_search
                    GROUP BY memory_id HAVING COUNT(*) <> 1
                 )),
                (SELECT COUNT(*)
                 FROM memory_search s
                 JOIN memory_items m ON m.memory_id = s.memory_id
                 WHERE s.title <> m.title
                    OR s.body <> m.body
                    OR COALESCE(s.context, '') <> COALESCE(m.context, '')
                    OR COALESCE(s.why_it_matters, '') <> COALESCE(m.why_it_matters, ''))",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .map_err(database_error)?;
    if missing != 0 || orphaned != 0 || duplicated != 0 || stale != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "memory search projection is inconsistent: missing={missing}, orphaned={orphaned}, duplicated={duplicated}, stale={stale}"
            ),
        ));
    }
    Ok(())
}

fn database_error(error: rusqlite::Error) -> io::Error {
    io::Error::other(error)
}

#[cfg(test)]
mod tests {
    use std::io;

    use tempfile::tempdir;

    use super::{MemoryCapture, NativeGraphStore, read_memory_item};

    #[test]
    fn opens_an_empty_database_at_current_schema_version() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let connection = rusqlite::Connection::open(&store.database_path).expect("database");
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("schema version");
        assert_eq!(version, super::CURRENT_SCHEMA_VERSION);
    }

    #[test]
    fn v8_migration_preserves_canonical_graph_source_and_layout_rows() {
        let state = tempdir().expect("native graph state");
        let database_path = state.path().join("brain.sqlite3");
        let connection = rusqlite::Connection::open(&database_path).expect("v8 database");
        connection
            .execute_batch(
                "PRAGMA foreign_keys = ON;
                 CREATE TABLE nodes(path TEXT PRIMARY KEY NOT NULL, title TEXT NOT NULL);
                 CREATE TABLE canonical_nodes(
                    id TEXT PRIMARY KEY NOT NULL,
                    declared_brain_id TEXT UNIQUE,
                    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
                 );
                 CREATE TABLE source_documents(
                    source_path TEXT PRIMARY KEY NOT NULL,
                    canonical_node_id TEXT NOT NULL REFERENCES canonical_nodes(id) ON DELETE RESTRICT
                 );
                 CREATE TABLE edges(
                    source_path TEXT NOT NULL REFERENCES nodes(path) ON DELETE CASCADE,
                    target_path TEXT NOT NULL REFERENCES nodes(path) ON DELETE CASCADE,
                    PRIMARY KEY(source_path, target_path)
                 );
                 CREATE TABLE layout_profiles(
                    profile_id TEXT NOT NULL,
                    dimension INTEGER NOT NULL CHECK(dimension IN (2, 3)),
                    revision INTEGER NOT NULL DEFAULT 0,
                    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                    PRIMARY KEY(profile_id, dimension)
                 );
                 CREATE TABLE node_layouts(
                    profile_id TEXT NOT NULL,
                    dimension INTEGER NOT NULL,
                    canonical_node_id TEXT NOT NULL REFERENCES canonical_nodes(id) ON DELETE CASCADE,
                    x REAL NOT NULL,
                    y REAL NOT NULL,
                    z REAL NOT NULL DEFAULT 0,
                    pinned INTEGER NOT NULL DEFAULT 0,
                    PRIMARY KEY(profile_id, dimension, canonical_node_id),
                    FOREIGN KEY(profile_id, dimension)
                        REFERENCES layout_profiles(profile_id, dimension) ON DELETE CASCADE
                 );
                 INSERT INTO nodes(path, title) VALUES
                    ('Beyin.md', 'Beyin'),
                    ('Projeler/Brain-MCP.md', 'Brain-MCP');
                 INSERT INTO edges(source_path, target_path)
                    VALUES ('Beyin.md', 'Projeler/Brain-MCP.md');
                 INSERT INTO canonical_nodes(id, declared_brain_id)
                    VALUES ('node-brain-mcp', 'brain-mcp');
                 INSERT INTO source_documents(source_path, canonical_node_id)
                    VALUES ('Projeler/Brain-MCP.md', 'node-brain-mcp');
                 INSERT INTO layout_profiles(profile_id, dimension, revision)
                    VALUES ('global', 2, 7);
                 INSERT INTO node_layouts(
                    profile_id, dimension, canonical_node_id, x, y, z, pinned
                 ) VALUES ('global', 2, 'node-brain-mcp', 12.5, -3.0, 0.0, 1);
                 PRAGMA user_version = 8;",
            )
            .expect("seed v8 fixture");
        drop(connection);

        let store = NativeGraphStore::open(state.path()).expect("migrate v8 database");
        let connection =
            rusqlite::Connection::open(&store.database_path).expect("migrated database");
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("schema version");
        assert_eq!(version, 10);
        let preserved: (String, String, i64, f64, i64) = connection
            .query_row(
                "SELECT s.canonical_node_id, e.target_path, p.revision, l.x, l.pinned
                 FROM source_documents s
                 JOIN edges e ON e.source_path = 'Beyin.md'
                 JOIN layout_profiles p ON p.profile_id = 'global' AND p.dimension = 2
                 JOIN node_layouts l ON l.profile_id = p.profile_id AND l.dimension = p.dimension
                 WHERE s.source_path = 'Projeler/Brain-MCP.md'",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .expect("preserved v8 rows");
        assert_eq!(
            preserved,
            (
                "node-brain-mcp".to_owned(),
                "Projeler/Brain-MCP.md".to_owned(),
                7,
                12.5,
                1,
            )
        );
    }

    #[test]
    fn migration_rejects_v8_foreign_key_corruption_without_advancing_version() {
        let state = tempdir().expect("native graph state");
        let database_path = state.path().join("brain.sqlite3");
        let connection = rusqlite::Connection::open(&database_path).expect("v8 database");
        connection
            .execute_batch(
                "PRAGMA foreign_keys = OFF;
                 CREATE TABLE canonical_nodes(
                    id TEXT PRIMARY KEY NOT NULL,
                    declared_brain_id TEXT UNIQUE,
                    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
                 );
                 CREATE TABLE source_documents(
                    source_path TEXT PRIMARY KEY NOT NULL,
                    canonical_node_id TEXT NOT NULL REFERENCES canonical_nodes(id) ON DELETE RESTRICT
                 );
                 INSERT INTO source_documents(source_path, canonical_node_id)
                    VALUES ('Dangling.md', 'missing-node');
                 PRAGMA user_version = 8;",
            )
            .expect("seed corrupt v8 fixture");
        drop(connection);

        let error =
            NativeGraphStore::open(state.path()).expect_err("corruption must block migration");
        assert_eq!(error.kind(), io::ErrorKind::Other);

        let connection =
            rusqlite::Connection::open(&database_path).expect("database after rejection");
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("schema version");
        let dangling: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM source_documents WHERE canonical_node_id = 'missing-node'",
                [],
                |row| row.get(0),
            )
            .expect("dangling row remains inspectable");
        assert_eq!(version, 8);
        assert_eq!(dangling, 1);
    }

    #[test]
    fn v9_migration_adds_evidence_ledger_without_losing_memory() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("create current fixture");
        let memory = store
            .capture_memory(MemoryCapture {
                memory_type: "semantic".to_owned(),
                authority: "agent_interpretation".to_owned(),
                origin_actor: "agent:hermes".to_owned(),
                captured_by: "agent:hermes".to_owned(),
                interpreted_by: Some("agent:hermes".to_owned()),
                confirmed_by: None,
                owner_id: "user:owner".to_owned(),
                scope: "project/brain-mcp".to_owned(),
                title: "V9 migration fixture".to_owned(),
                body: "Bu satır v10 migration sırasında korunmalıdır.".to_owned(),
                context: None,
                why_it_matters: None,
                provenance: Some("integration-fixture".to_owned()),
                confidence: Some(0.8),
                freshness_at: None,
                importance: 0.6,
                pinned: false,
                expires_at: None,
            })
            .expect("memory");
        let database_path = store.database_path.clone();
        drop(store);

        let connection = rusqlite::Connection::open(&database_path).expect("v9 fixture database");
        connection
            .execute_batch(
                "DROP TABLE memory_evidence;
                 PRAGMA user_version = 9;",
            )
            .expect("downgrade fixture metadata to v9");
        drop(connection);

        let migrated = NativeGraphStore::open(state.path()).expect("migrate v9 to v10");
        let connection = rusqlite::Connection::open(&migrated.database_path).expect("database");
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("schema version");
        let preserved: (String, i64, String) = connection
            .query_row(
                "SELECT title, revision, status FROM memory_items WHERE memory_id = ?1",
                [&memory.memory_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("preserved memory");
        let evidence_table: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'table' AND name = 'memory_evidence'",
                [],
                |row| row.get(0),
            )
            .expect("evidence table");
        assert_eq!(version, 10);
        assert_eq!(
            preserved,
            ("V9 migration fixture".to_owned(), 1, "candidate".to_owned())
        );
        assert_eq!(evidence_table, 1);
    }

    #[test]
    fn current_version_marker_with_missing_schema_fails_closed() {
        let state = tempdir().expect("native graph state");
        let database_path = state.path().join("brain.sqlite3");
        let connection = rusqlite::Connection::open(&database_path).expect("database");
        connection
            .execute_batch(
                "PRAGMA user_version = 10;
                 CREATE TABLE sentinel(value TEXT NOT NULL);
                 INSERT INTO sentinel(value) VALUES ('untouched');",
            )
            .expect("malformed current fixture");
        drop(connection);

        let error = NativeGraphStore::open(state.path()).expect_err("missing schema must fail");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        let connection = rusqlite::Connection::open(database_path).expect("database");
        let sentinel: String = connection
            .query_row("SELECT value FROM sentinel", [], |row| row.get(0))
            .expect("sentinel");
        assert_eq!(sentinel, "untouched");
    }

    #[test]
    fn unsupported_legacy_schema_fails_closed_without_mutation() {
        let state = tempdir().expect("native graph state");
        let database_path = state.path().join("brain.sqlite3");
        let connection = rusqlite::Connection::open(&database_path).expect("database");
        connection
            .execute_batch(
                "PRAGMA user_version = 7;
                 CREATE TABLE legacy_sentinel(value TEXT NOT NULL);
                 INSERT INTO legacy_sentinel(value) VALUES ('preserve-me');",
            )
            .expect("legacy fixture");
        drop(connection);

        let error = NativeGraphStore::open(state.path()).expect_err("legacy schema must fail");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        let connection = rusqlite::Connection::open(database_path).expect("database");
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("version");
        let sentinel: String = connection
            .query_row("SELECT value FROM legacy_sentinel", [], |row| row.get(0))
            .expect("sentinel");
        assert_eq!(version, 7);
        assert_eq!(sentinel, "preserve-me");
    }

    #[test]
    fn future_schema_is_rejected_without_downgrade_or_mutation() {
        let state = tempdir().expect("native graph state");
        let database_path = state.path().join("brain.sqlite3");
        let connection = rusqlite::Connection::open(&database_path).expect("future database");
        connection
            .execute_batch(
                "CREATE TABLE future_only(id TEXT PRIMARY KEY, payload TEXT NOT NULL);
                 INSERT INTO future_only(id, payload) VALUES ('future-1', 'must survive');
                 PRAGMA user_version = 11;",
            )
            .expect("seed future fixture");
        drop(connection);

        let error =
            NativeGraphStore::open(state.path()).expect_err("future schema must be rejected");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);

        let connection =
            rusqlite::Connection::open(&database_path).expect("future database after rejection");
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("future schema version");
        let payload: String = connection
            .query_row(
                "SELECT payload FROM future_only WHERE id = 'future-1'",
                [],
                |row| row.get(0),
            )
            .expect("future row survives");
        let memory_tables: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'memory_items'",
                [],
                |row| row.get(0),
            )
            .expect("no mutation");
        assert_eq!(version, 11);
        assert_eq!(payload, "must survive");
        assert_eq!(memory_tables, 0);
    }

    #[test]
    fn schema_v10_creates_memory_evidence_ledger() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let connection = rusqlite::Connection::open(&store.database_path).expect("database");
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("schema version");
        let evidence_table: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'table' AND name = 'memory_evidence'",
                [],
                |row| row.get(0),
            )
            .expect("evidence table");
        assert_eq!(version, 10);
        assert_eq!(evidence_table, 1);
    }

    #[test]
    fn schema_v10_creates_memory_projection_events_relations_evidence_and_search() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let connection = rusqlite::Connection::open(&store.database_path).expect("database");
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("schema version");
        assert_eq!(version, 10);

        let tables = [
            "memory_items",
            "memory_events",
            "memory_relations",
            "memory_proposals",
            "memory_evidence",
            "memory_search",
        ];
        for table in tables {
            let exists: i64 = connection
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE name = ?1",
                    [table],
                    |row| row.get(0),
                )
                .expect("table lookup");
            assert_eq!(exists, 1, "missing {table}");
        }

        let columns = connection
            .prepare("PRAGMA table_info(memory_items)")
            .expect("columns")
            .query_map([], |row| row.get::<_, String>(1))
            .expect("column rows")
            .collect::<Result<Vec<_>, _>>()
            .expect("column names");
        for required in [
            "memory_id",
            "revision",
            "memory_type",
            "authority",
            "origin_actor",
            "captured_by",
            "interpreted_by",
            "confirmed_by",
            "owner_id",
            "scope",
            "title",
            "body",
            "context",
            "why_it_matters",
            "status",
            "provenance",
            "confidence",
            "freshness_at",
            "importance",
            "salience",
            "pinned",
            "expires_at",
        ] {
            assert!(
                columns.iter().any(|column| column == required),
                "missing {required}"
            );
        }
    }

    #[test]
    fn capture_rejects_direct_human_confirmation_and_capture_time_confirmer() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let base = MemoryCapture {
            memory_type: "semantic".to_owned(),
            authority: "human_confirmed".to_owned(),
            origin_actor: "user:owner".to_owned(),
            captured_by: "agent:hermes".to_owned(),
            interpreted_by: None,
            confirmed_by: Some("user:owner".to_owned()),
            owner_id: "user:owner".to_owned(),
            scope: "shared".to_owned(),
            title: "Doğrudan canonical yazım reddedilir".to_owned(),
            body: "İnsan onayı ayrı ve güvenilir promotion hattından gelmelidir.".to_owned(),
            context: None,
            why_it_matters: None,
            provenance: Some("security-test".to_owned()),
            confidence: Some(1.0),
            freshness_at: None,
            importance: 1.0,
            pinned: false,
            expires_at: None,
        };
        let direct = store
            .capture_memory(base.clone())
            .expect_err("direct human confirmation must fail");
        assert_eq!(direct.kind(), io::ErrorKind::PermissionDenied);

        let with_confirmer = store
            .capture_memory(MemoryCapture {
                authority: "human_asserted".to_owned(),
                confirmed_by: Some("user:fake".to_owned()),
                ..base
            })
            .expect_err("capture-time confirmer must fail");
        assert_eq!(with_confirmer.kind(), io::ErrorKind::PermissionDenied);

        let connection = store.connection().expect("database");
        let count: i64 = connection
            .query_row("SELECT COUNT(*) FROM memory_items", [], |row| row.get(0))
            .expect("memory count");
        assert_eq!(count, 0);
    }

    #[test]
    fn capture_preserves_human_origin_agent_authorship_and_readable_content() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let memory = store
            .capture_memory(MemoryCapture {
                memory_type: "semantic".to_owned(),
                authority: "human_asserted".to_owned(),
                origin_actor: "user:owner".to_owned(),
                captured_by: "agent:hermes".to_owned(),
                interpreted_by: Some("agent:hermes".to_owned()),
                confirmed_by: None,
                owner_id: "user:owner".to_owned(),
                scope: "shared".to_owned(),
                title: "Brain notları insan tarafından anlaşılır kalmalı".to_owned(),
                body: "Brain'deki kalıcı notlar, bağlamı olmayan bir insan veya ajan tarafından doğal biçimde anlaşılabilmelidir.".to_owned(),
                context: Some("Kullanıcı, ortak ajan belleğinin makine diline dönüşmemesi gerektiğini belirtti.".to_owned()),
                why_it_matters: Some("Bu bellek, ajanlar değişse bile kullanıcının uzun vadeli ikinci hafızası olarak kalacaktır.".to_owned()),
                provenance: Some("direct-user-statement".to_owned()),
                confidence: Some(1.0),
                freshness_at: None,
                importance: 0.9,
                pinned: true,
                expires_at: None,
            })
            .expect("capture memory");

        assert!(memory.memory_id.starts_with("mem_"));
        assert_eq!(memory.origin_actor, "user:owner");
        assert_eq!(memory.captured_by, "agent:hermes");
        assert_eq!(memory.authority, "human_asserted");
        assert!(memory.body.contains("doğal biçimde anlaşılabilmelidir"));

        let connection = rusqlite::Connection::open(&store.database_path).expect("database");
        let event_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM memory_events WHERE memory_id = ?1 AND event_type = 'created'",
                [&memory.memory_id],
                |row| row.get(0),
            )
            .expect("creation event");
        assert_eq!(event_count, 1);
        let search_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM memory_search WHERE memory_search MATCH 'anlaşılır'",
                [],
                |row| row.get(0),
            )
            .expect("search row");
        assert_eq!(search_count, 1);
    }

    #[test]
    fn recall_ranks_trusted_human_memory_above_agent_candidate_and_explains_score() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let trusted = store
            .capture_memory(MemoryCapture {
                memory_type: "procedural".to_owned(),
                authority: "human_asserted".to_owned(),
                origin_actor: "user:owner".to_owned(),
                captured_by: "agent:hermes".to_owned(),
                interpreted_by: None,
                confirmed_by: None,
                owner_id: "user:owner".to_owned(),
                scope: "project/brain-mcp".to_owned(),
                title: "Rust test yaklaşımı".to_owned(),
                body: "Rust testleri davranış testiyle başlamalı ve gerçek SQLite store üzerinde çalışmalıdır.".to_owned(),
                context: Some("Brain MCP geliştirme süreci".to_owned()),
                why_it_matters: Some("Bellek katmanının güvenilir kalmasını sağlar.".to_owned()),
                provenance: Some("direct-user-statement".to_owned()),
                confidence: Some(1.0),
                freshness_at: Some("2026-07-29T00:00:00Z".to_owned()),
                importance: 0.95,
                pinned: true,
                expires_at: None,
            })
            .expect("trusted memory");
        store
            .capture_memory(MemoryCapture {
                memory_type: "procedural".to_owned(),
                authority: "agent_interpretation".to_owned(),
                origin_actor: "agent:opencode".to_owned(),
                captured_by: "agent:opencode".to_owned(),
                interpreted_by: Some("agent:opencode".to_owned()),
                confirmed_by: None,
                owner_id: "user:owner".to_owned(),
                scope: "project/brain-mcp".to_owned(),
                title: "Rust test yaklaşımı".to_owned(),
                body: "Rust testleri için bir test yaklaşımı kullanılabilir.".to_owned(),
                context: Some("Geçici ajan tahmini".to_owned()),
                why_it_matters: None,
                provenance: None,
                confidence: Some(0.3),
                freshness_at: Some("2025-01-01T00:00:00Z".to_owned()),
                importance: 0.2,
                pinned: false,
                expires_at: None,
            })
            .expect("agent candidate");

        let hits = store
            .recall_memory(
                "Rust test",
                &["project/brain-mcp"],
                10,
                "2026-07-29T12:00:00Z",
            )
            .expect("recall");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].memory.memory_id, trusted.memory_id);
        assert!(hits[0].score > hits[1].score);
        assert!(hits[0].reasons.text > 0.0);
        assert!(hits[0].reasons.authority > 0.0);
        assert!(hits[0].reasons.confidence > 0.0);
        assert!(hits[0].reasons.importance > 0.0);
        assert!(hits[0].reasons.pin > 0.0);
    }

    #[test]
    fn memory_checkpoint_renders_natural_markdown_without_machine_metadata() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let memory = store
            .capture_memory(MemoryCapture {
                memory_type: "semantic".to_owned(),
                authority: "human_asserted".to_owned(),
                origin_actor: "user:owner".to_owned(),
                captured_by: "agent:hermes".to_owned(),
                interpreted_by: None,
                confirmed_by: None,
                owner_id: "user:owner".to_owned(),
                scope: "shared".to_owned(),
                title: "Ortak bellek insan tarafından okunabilir olmalı".to_owned(),
                body:
                    "Notlar, onları ilk kez gören insan ve ajanlar tarafından anlaşılabilmelidir."
                        .to_owned(),
                context: Some(
                    "Bu karar ortak ikinci beynin uzun ömürlü olması için alındı.".to_owned(),
                ),
                why_it_matters: Some(
                    "Ajan veya araç değiştiğinde bilginin anlamı kaybolmamalıdır.".to_owned(),
                ),
                provenance: Some("direct-user-statement".to_owned()),
                confidence: Some(1.0),
                freshness_at: None,
                importance: 0.9,
                pinned: true,
                expires_at: None,
            })
            .expect("memory");

        let markdown = store
            .memory_checkpoint(&memory.memory_id)
            .expect("human-readable checkpoint");
        assert!(markdown.starts_with("# Ortak bellek insan tarafından okunabilir olmalı"));
        assert!(markdown.contains("## Bağlam"));
        assert!(markdown.contains("## Neden önemli?"));
        assert!(markdown.contains("owner tarafından ifade edildi"));
        assert!(markdown.contains("Hermes tarafından kayda dönüştürüldü"));
        assert!(!markdown.contains(&memory.memory_id));
        assert!(!markdown.contains("origin_actor"));
        assert!(!markdown.contains("{\""));
    }

    #[test]
    fn agent_candidate_requires_confirmed_revision_bound_promotion() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let candidate = store
            .capture_memory(MemoryCapture {
                memory_type: "semantic".to_owned(),
                authority: "agent_interpretation".to_owned(),
                origin_actor: "agent:opencode".to_owned(),
                captured_by: "agent:opencode".to_owned(),
                interpreted_by: Some("agent:opencode".to_owned()),
                confirmed_by: None,
                owner_id: "user:owner".to_owned(),
                scope: "project/brain-mcp".to_owned(),
                title: "Ortak store istemciden bağımsızdır".to_owned(),
                body: "Brain MCP aynı bellek store'unu farklı agentic istemcilere sunar."
                    .to_owned(),
                context: Some("OpenCode depo incelemesinden çıkarılan aday bilgi.".to_owned()),
                why_it_matters: None,
                provenance: Some("repository-observation".to_owned()),
                confidence: Some(0.72),
                freshness_at: None,
                importance: 0.7,
                pinned: false,
                expires_at: None,
            })
            .expect("candidate");
        assert_eq!(candidate.status, "candidate");

        let proposal = store
            .propose_memory_promotion(
                &candidate.memory_id,
                "agent:hermes",
                "Depo gözlemi kullanıcı doğrulamasına sunuldu.",
            )
            .expect("promotion proposal");
        assert_eq!(proposal.expected_revision, 1);
        let error = store
            .apply_memory_promotion(&proposal.proposal_id, false, "user:owner")
            .expect_err("confirmation is mandatory");
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);

        let reinforcement = store
            .reinforce_memory(super::MemoryReinforcementInput {
                memory_id: candidate.memory_id.clone(),
                evidence_id: "promotion-stale-evidence".to_owned(),
                evidence_type: "agent_observation".to_owned(),
                actor_id: "agent:hermes".to_owned(),
                provenance: "security-test".to_owned(),
                reason: "Revision-bound proposal stale davranışı test ediliyor.".to_owned(),
                strength: 0.2,
            })
            .expect("revision-changing reinforcement");
        assert_eq!(reinforcement.memory.revision, 2);
        let stale_error = store
            .apply_memory_promotion(&proposal.proposal_id, true, "user:owner")
            .expect_err("stale revision must fail without committing side effects");
        assert_eq!(stale_error.kind(), io::ErrorKind::InvalidData);
        let connection = rusqlite::Connection::open(&store.database_path).expect("database");
        let stale_status: String = connection
            .query_row(
                "SELECT status FROM memory_proposals WHERE proposal_id = ?1",
                [&proposal.proposal_id],
                |row| row.get(0),
            )
            .expect("proposal status");
        assert_eq!(stale_status, "pending");
        drop(connection);

        let current_proposal = store
            .propose_memory_promotion(
                &candidate.memory_id,
                "agent:hermes",
                "Güncel revision kullanıcı doğrulamasına sunuldu.",
            )
            .expect("current promotion proposal");
        assert_eq!(current_proposal.expected_revision, 2);
        let promoted = store
            .apply_memory_promotion(&current_proposal.proposal_id, true, "user:owner")
            .expect("confirmed promotion");
        assert_eq!(promoted.revision, 3);
        assert_eq!(promoted.authority, "human_confirmed");
        assert_eq!(promoted.status, "active");
        assert_eq!(promoted.confirmed_by.as_deref(), Some("user:owner"));

        let connection = rusqlite::Connection::open(&store.database_path).expect("database");
        let events: Vec<String> = connection
            .prepare("SELECT event_type FROM memory_events WHERE memory_id = ?1 ORDER BY event_id")
            .expect("events")
            .query_map([candidate.memory_id], |row| row.get(0))
            .expect("event rows")
            .collect::<Result<Vec<_>, _>>()
            .expect("event types");
        assert_eq!(
            events,
            [
                "created",
                "promotion_proposed",
                "reinforced",
                "promotion_proposed",
                "promoted"
            ]
        );
    }

    #[test]
    fn timestamps_are_rfc3339_validated_and_compared_as_instants() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let base = MemoryCapture {
            memory_type: "working".to_owned(),
            authority: "working_candidate".to_owned(),
            origin_actor: "agent:hermes".to_owned(),
            captured_by: "agent:hermes".to_owned(),
            interpreted_by: Some("agent:hermes".to_owned()),
            confirmed_by: None,
            owner_id: "user:owner".to_owned(),
            scope: "session/hermes/time-test".to_owned(),
            title: "Offset expiry needle".to_owned(),
            body: "Equivalent RFC3339 offsets must represent the same instant.".to_owned(),
            context: None,
            why_it_matters: None,
            provenance: Some("security-test".to_owned()),
            confidence: Some(0.7),
            freshness_at: Some("2026-07-29T12:00:00Z".to_owned()),
            importance: 0.5,
            pinned: false,
            expires_at: Some("2099-01-01T00:00:00+02:00".to_owned()),
        };
        let memory = store
            .capture_memory(base.clone())
            .expect("valid offset expiry");
        let before = store
            .recall_memory(
                "offset expiry needle",
                &["session/hermes/time-test"],
                10,
                "2098-12-31T21:59:59Z",
            )
            .expect("recall before expiry");
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].memory.memory_id, memory.memory_id);
        let at_same_instant = store
            .recall_memory(
                "offset expiry needle",
                &["session/hermes/time-test"],
                10,
                "2098-12-31T22:00:00Z",
            )
            .expect("recall at expiry");
        assert!(at_same_instant.is_empty());

        let mut malformed = base.clone();
        malformed.title = "Malformed timestamp".to_owned();
        malformed.expires_at = Some("not-a-date".to_owned());
        assert_eq!(
            store
                .capture_memory(malformed)
                .expect_err("malformed expiry must fail")
                .kind(),
            io::ErrorKind::InvalidInput
        );
        let mut expired = base.clone();
        expired.title = "Past timestamp".to_owned();
        expired.expires_at = Some("2000-01-01T00:00:00Z".to_owned());
        assert_eq!(
            store
                .capture_memory(expired)
                .expect_err("past expiry must fail")
                .kind(),
            io::ErrorKind::InvalidInput
        );
        let mut leap_day = base;
        leap_day.title = "Leap-day expiry".to_owned();
        leap_day.expires_at = Some("2096-02-29T00:00:00Z".to_owned());
        store.capture_memory(leap_day).expect("valid leap day");
        assert_eq!(
            store
                .recall_memory("needle", &["session/hermes/time-test"], 10, "invalid")
                .expect_err("invalid recall now must fail")
                .kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(
            store
                .apply_memory_decay("invalid", "system:decay")
                .expect_err("invalid decay time must fail")
                .kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn memory_search_drift_fails_closed_and_transactional_repair_restores_projection() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let memory = store
            .capture_memory(MemoryCapture {
                memory_type: "semantic".to_owned(),
                authority: "agent_interpretation".to_owned(),
                origin_actor: "agent:hermes".to_owned(),
                captured_by: "agent:hermes".to_owned(),
                interpreted_by: Some("agent:hermes".to_owned()),
                confirmed_by: None,
                owner_id: "user:owner".to_owned(),
                scope: "project/brain-mcp".to_owned(),
                title: "FTS health".to_owned(),
                body: "Projection drift must fail closed.".to_owned(),
                context: None,
                why_it_matters: None,
                provenance: Some("security-test".to_owned()),
                confidence: Some(0.8),
                freshness_at: None,
                importance: 0.5,
                pinned: false,
                expires_at: None,
            })
            .expect("memory");
        let database = state.path().join("brain.sqlite3");
        let connection = rusqlite::Connection::open(&database).expect("database");
        connection
            .execute(
                "DELETE FROM memory_search WHERE memory_id = ?1",
                [&memory.memory_id],
            )
            .expect("delete projection");
        drop(connection);
        assert_eq!(
            NativeGraphStore::open(state.path())
                .expect_err("missing FTS row must fail")
                .kind(),
            io::ErrorKind::InvalidData
        );
        NativeGraphStore::repair_memory_search(state.path()).expect("repair missing row");
        NativeGraphStore::open(state.path()).expect("open repaired store");

        let connection = rusqlite::Connection::open(&database).expect("database");
        connection
            .execute(
                "INSERT INTO memory_search(memory_id, title, body, context, why_it_matters)
                 SELECT memory_id, title, body, context, why_it_matters
                 FROM memory_items WHERE memory_id = ?1",
                [&memory.memory_id],
            )
            .expect("duplicate projection");
        drop(connection);
        assert_eq!(
            NativeGraphStore::open(state.path())
                .expect_err("duplicate FTS row must fail")
                .kind(),
            io::ErrorKind::InvalidData
        );
        NativeGraphStore::repair_memory_search(state.path()).expect("repair duplicate row");

        let connection = rusqlite::Connection::open(&database).expect("database");
        connection
            .execute(
                "UPDATE memory_search SET title = 'stale projection' WHERE memory_id = ?1",
                [&memory.memory_id],
            )
            .expect("stale projection");
        drop(connection);
        assert_eq!(
            NativeGraphStore::open(state.path())
                .expect_err("stale FTS row must fail")
                .kind(),
            io::ErrorKind::InvalidData
        );
        NativeGraphStore::repair_memory_search(state.path()).expect("repair stale row");
        let repaired = NativeGraphStore::open(state.path()).expect("open final repaired store");
        let hits = repaired
            .recall_memory(
                "projection drift",
                &["project/brain-mcp"],
                10,
                "2026-07-29T12:00:00Z",
            )
            .expect("recall repaired projection");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].memory.memory_id, memory.memory_id);
    }

    #[test]
    fn owner_and_scope_filters_are_applied_before_recall_candidate_limit() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        for index in 0..200 {
            store
                .capture_memory(MemoryCapture {
                    memory_type: "semantic".to_owned(),
                    authority: "agent_interpretation".to_owned(),
                    origin_actor: "agent:other".to_owned(),
                    captured_by: "agent:other".to_owned(),
                    interpreted_by: Some("agent:other".to_owned()),
                    confirmed_by: None,
                    owner_id: "user:other".to_owned(),
                    scope: "project/other".to_owned(),
                    title: format!("Security needle unauthorized {index}"),
                    body: "Security needle unauthorized memory".to_owned(),
                    context: None,
                    why_it_matters: None,
                    provenance: Some("security-regression".to_owned()),
                    confidence: Some(0.9),
                    freshness_at: Some("2026-07-29T00:00:00Z".to_owned()),
                    importance: 0.9,
                    pinned: false,
                    expires_at: None,
                })
                .expect("unauthorized fixture");
        }
        let allowed = store
            .capture_memory(MemoryCapture {
                memory_type: "semantic".to_owned(),
                authority: "agent_interpretation".to_owned(),
                origin_actor: "user:owner".to_owned(),
                captured_by: "agent:hermes".to_owned(),
                interpreted_by: Some("agent:hermes".to_owned()),
                confirmed_by: None,
                owner_id: "user:owner".to_owned(),
                scope: "project/brain-mcp".to_owned(),
                title: "Security needle allowed".to_owned(),
                body: "Security needle authorized memory".to_owned(),
                context: None,
                why_it_matters: None,
                provenance: Some("security-regression".to_owned()),
                confidence: Some(0.8),
                freshness_at: Some("2026-07-29T00:00:00Z".to_owned()),
                importance: 0.5,
                pinned: false,
                expires_at: None,
            })
            .expect("authorized fixture");

        let hits = store
            .recall_memory_with_owner_context(
                "security needle",
                &["project/brain-mcp"],
                Some("user:owner"),
                10,
                "2026-07-29T01:00:00Z",
                Some("agent:hermes"),
                Some("project/brain-mcp"),
                &[],
            )
            .expect("owner scoped recall");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].memory.memory_id, allowed.memory_id);
        assert_eq!(hits[0].memory.owner_id, "user:owner");
    }

    #[test]
    fn contextual_recall_explains_graph_actor_and_project_proximity() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let capture = |title: &str, actor: &str, scope: &str| MemoryCapture {
            memory_type: "semantic".to_owned(),
            authority: "agent_interpretation".to_owned(),
            origin_actor: actor.to_owned(),
            captured_by: actor.to_owned(),
            interpreted_by: Some(actor.to_owned()),
            confirmed_by: None,
            owner_id: "user:owner".to_owned(),
            scope: scope.to_owned(),
            title: title.to_owned(),
            body: "Deterministik release checklist her deploy öncesinde uygulanmalıdır.".to_owned(),
            context: None,
            why_it_matters: None,
            provenance: Some("test-fixture".to_owned()),
            confidence: Some(0.8),
            freshness_at: None,
            importance: 0.5,
            pinned: false,
            expires_at: None,
        };
        let anchor = store
            .capture_memory(capture(
                "Aktif Brain-MCP release görevi",
                "agent:hermes",
                "project/brain-mcp",
            ))
            .expect("anchor");
        let linked = store
            .capture_memory(capture(
                "Bağlı release checklist",
                "agent:hermes",
                "project/brain-mcp",
            ))
            .expect("linked");
        let unlinked = store
            .capture_memory(capture(
                "Bağsız release checklist",
                "agent:opencode",
                "shared",
            ))
            .expect("unlinked");
        store
            .record_memory_relation(
                &anchor.memory_id,
                &linked.memory_id,
                "used_in",
                "Checklist aktif Brain-MCP release görevine uygulanır.",
                "agent:hermes",
            )
            .expect("relation");

        let hits = store
            .recall_memory_with_context(
                "deterministik release checklist",
                &["project/brain-mcp", "shared"],
                10,
                "2026-07-29T12:00:00Z",
                Some("agent:hermes"),
                Some("project/brain-mcp"),
                &[&anchor.memory_id],
            )
            .expect("contextual recall");
        let linked_hit = hits
            .iter()
            .find(|hit| hit.memory.memory_id == linked.memory_id)
            .expect("linked hit");
        let unlinked_hit = hits
            .iter()
            .find(|hit| hit.memory.memory_id == unlinked.memory_id)
            .expect("unlinked hit");
        assert!(linked_hit.score > unlinked_hit.score);
        assert!(linked_hit.reasons.graph_proximity > 0.0);
        assert!(linked_hit.reasons.actor > 0.0);
        assert!(linked_hit.reasons.same_scope > 0.0);
        assert_eq!(unlinked_hit.reasons.graph_proximity, 0.0);
        assert_eq!(unlinked_hit.reasons.actor, 0.0);
        assert_eq!(unlinked_hit.reasons.same_scope, 0.0);
    }

    #[test]
    fn contradiction_preserves_both_memories_and_is_visible_in_recall_score() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let first = store
            .capture_memory(MemoryCapture {
                memory_type: "semantic".to_owned(),
                authority: "human_asserted".to_owned(),
                origin_actor: "user:owner".to_owned(),
                captured_by: "agent:hermes".to_owned(),
                interpreted_by: None,
                confirmed_by: None,
                owner_id: "user:owner".to_owned(),
                scope: "shared".to_owned(),
                title: "Bellek veritabanı tercihi".to_owned(),
                body: "Bellek veritabanı yalnız Markdown dosyalarından oluşmalıdır.".to_owned(),
                context: None,
                why_it_matters: None,
                provenance: Some("direct-user-statement".to_owned()),
                confidence: Some(0.8),
                freshness_at: None,
                importance: 0.7,
                pinned: false,
                expires_at: None,
            })
            .expect("first memory");
        let second = store
            .capture_memory(MemoryCapture {
                memory_type: "semantic".to_owned(),
                authority: "human_asserted".to_owned(),
                origin_actor: "user:owner".to_owned(),
                captured_by: "agent:hermes".to_owned(),
                interpreted_by: None,
                confirmed_by: None,
                owner_id: "user:owner".to_owned(),
                scope: "shared".to_owned(),
                title: "Bellek veritabanı tercihi güncellendi".to_owned(),
                body: "Bellek veritabanı SQLite canonical store ve okunabilir Markdown projection kullanmalıdır.".to_owned(),
                context: None,
                why_it_matters: None,
                provenance: Some("direct-user-statement".to_owned()),
                confidence: Some(1.0),
                freshness_at: None,
                importance: 0.9,
                pinned: false,
                expires_at: None,
            })
            .expect("second memory");
        store
            .record_memory_relation(
                &second.memory_id,
                &first.memory_id,
                "contradicts",
                "Yeni karar önceki yalnız-Markdown yaklaşımıyla çelişiyor.",
                "agent:hermes",
            )
            .expect("contradiction relation");

        let hits = store
            .recall_memory("Bellek veritabanı", &["shared"], 10, "2026-07-29T12:00:00Z")
            .expect("recall");
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().all(|hit| hit.reasons.contradiction < 0.0));
        let connection = rusqlite::Connection::open(&store.database_path).expect("database");
        let relation_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM memory_relations WHERE relation = 'contradicts'",
                [],
                |row| row.get(0),
            )
            .expect("relation count");
        assert_eq!(relation_count, 1);
    }

    #[test]
    fn deterministic_decay_marks_weak_agent_candidate_stale_but_preserves_pinned_memory() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let candidate = store
            .capture_memory(MemoryCapture {
                memory_type: "episodic".to_owned(),
                authority: "agent_interpretation".to_owned(),
                origin_actor: "agent:opencode".to_owned(),
                captured_by: "agent:opencode".to_owned(),
                interpreted_by: Some("agent:opencode".to_owned()),
                confirmed_by: None,
                owner_id: "user:owner".to_owned(),
                scope: "session/opencode/decay-test".to_owned(),
                title: "Geçici build gözlemi".to_owned(),
                body: "Bir build sırasında geçici bir uyarı görüldü.".to_owned(),
                context: None,
                why_it_matters: None,
                provenance: Some("repository-observation".to_owned()),
                confidence: Some(0.4),
                freshness_at: Some("2026-07-29T00:00:00Z".to_owned()),
                importance: 0.4,
                pinned: false,
                expires_at: None,
            })
            .expect("candidate");
        let pinned = store
            .capture_memory(MemoryCapture {
                memory_type: "semantic".to_owned(),
                authority: "human_asserted".to_owned(),
                origin_actor: "user:owner".to_owned(),
                captured_by: "agent:hermes".to_owned(),
                interpreted_by: None,
                confirmed_by: None,
                owner_id: "user:owner".to_owned(),
                scope: "shared".to_owned(),
                title: "Kalıcı kullanıcı tercihi".to_owned(),
                body: "İnsan tarafından pinlenen bilgi otomatik olarak unutulmamalıdır.".to_owned(),
                context: None,
                why_it_matters: None,
                provenance: Some("direct-user-statement".to_owned()),
                confidence: Some(1.0),
                freshness_at: None,
                importance: 0.4,
                pinned: true,
                expires_at: None,
            })
            .expect("pinned");

        let other_owner = store
            .capture_memory(MemoryCapture {
                memory_type: "episodic".to_owned(),
                authority: "agent_interpretation".to_owned(),
                origin_actor: "agent:other".to_owned(),
                captured_by: "agent:other".to_owned(),
                interpreted_by: Some("agent:other".to_owned()),
                confirmed_by: None,
                owner_id: "user:other".to_owned(),
                scope: "project/other".to_owned(),
                title: "Başka sahibin geçici gözlemi".to_owned(),
                body: "Owner-scoped decay bu kaydı değiştirmemelidir.".to_owned(),
                context: None,
                why_it_matters: None,
                provenance: Some("security-test".to_owned()),
                confidence: Some(0.4),
                freshness_at: None,
                importance: 0.4,
                pinned: false,
                expires_at: None,
            })
            .expect("other owner");

        let changed = store
            .apply_memory_decay_for_owner("2099-07-29T00:00:00Z", "system:decay", "user:owner")
            .expect("decay");
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].memory_id, candidate.memory_id);
        assert_eq!(changed[0].status, "stale");
        assert!(changed[0].salience < 0.2);
        let pinned_after = read_memory_item(
            &rusqlite::Connection::open(&store.database_path).expect("database"),
            &pinned.memory_id,
        )
        .expect("read pinned")
        .expect("pinned exists");
        assert_eq!(pinned_after.revision, 1);
        assert_eq!(pinned_after.salience, 0.4);
        let other_after = read_memory_item(
            &rusqlite::Connection::open(&store.database_path).expect("database"),
            &other_owner.memory_id,
        )
        .expect("read other owner")
        .expect("other owner exists");
        assert_eq!(other_after.revision, 1);
        assert_eq!(other_after.salience, 0.4);
    }

    #[test]
    fn reinforcement_is_evidence_bound_idempotent_and_never_promotes_agent_authority() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let candidate = store
            .capture_memory(MemoryCapture {
                memory_type: "procedural".to_owned(),
                authority: "agent_interpretation".to_owned(),
                origin_actor: "agent:opencode".to_owned(),
                captured_by: "agent:opencode".to_owned(),
                interpreted_by: Some("agent:opencode".to_owned()),
                confirmed_by: None,
                owner_id: "user:owner".to_owned(),
                scope: "project/brain-mcp".to_owned(),
                title: "Release kontrol sırası".to_owned(),
                body: "Önce test, sonra release build ve son olarak canlı health kontrolü uygulanabilir.".to_owned(),
                context: Some("Ajan tarafından çıkarılan prosedür adayı".to_owned()),
                why_it_matters: Some("Tekrarlanan başarılı kullanım prosedürün değerini artırabilir.".to_owned()),
                provenance: Some("agent-observation".to_owned()),
                confidence: Some(0.5),
                freshness_at: None,
                importance: 0.2,
                pinned: false,
                expires_at: None,
            })
            .expect("candidate");
        let evidence = super::MemoryReinforcementInput {
            memory_id: candidate.memory_id.clone(),
            evidence_id: "run:release-smoke:2026-07-29".to_owned(),
            evidence_type: "successful_use".to_owned(),
            actor_id: "agent:hermes".to_owned(),
            provenance: "scripts/stdio-memory-smoke.py".to_owned(),
            reason: "Release sırası gerçek stdio smoke testinde başarıyla kullanıldı.".to_owned(),
            strength: 0.5,
        };

        let first = store
            .reinforce_memory(evidence.clone())
            .expect("first reinforcement");
        assert!(first.applied);
        assert_eq!(first.memory.revision, 2);
        assert_eq!(first.memory.authority, "agent_interpretation");
        assert_eq!(first.memory.status, "candidate");
        assert!((first.memory.salience - 0.3).abs() < f64::EPSILON);

        let second = store
            .reinforce_memory(evidence)
            .expect("idempotent reinforcement");
        assert!(!second.applied);
        assert_eq!(second.memory.revision, 2);
        assert!((second.memory.salience - 0.3).abs() < f64::EPSILON);

        let connection = rusqlite::Connection::open(&store.database_path).expect("database");
        let evidence_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM memory_evidence WHERE memory_id = ?1",
                [&candidate.memory_id],
                |row| row.get(0),
            )
            .expect("evidence count");
        let event_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM memory_events
                 WHERE memory_id = ?1 AND event_type = 'reinforced'",
                [&candidate.memory_id],
                |row| row.get(0),
            )
            .expect("event count");
        assert_eq!(evidence_count, 1);
        assert_eq!(event_count, 1);
    }

    #[test]
    fn supersession_preserves_old_memory_and_records_lifecycle_revision() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let old = store
            .capture_memory(MemoryCapture {
                memory_type: "semantic".to_owned(),
                authority: "human_asserted".to_owned(),
                origin_actor: "user:owner".to_owned(),
                captured_by: "agent:hermes".to_owned(),
                interpreted_by: None,
                confirmed_by: None,
                owner_id: "user:owner".to_owned(),
                scope: "project/brain-mcp".to_owned(),
                title: "Eski release kuralı".to_owned(),
                body: "Release yalnız unit test tamamlandığında yapılabilir.".to_owned(),
                context: None,
                why_it_matters: None,
                provenance: Some("direct-user-statement".to_owned()),
                confidence: Some(1.0),
                freshness_at: None,
                importance: 0.8,
                pinned: false,
                expires_at: None,
            })
            .expect("old memory");
        let replacement = store
            .capture_memory(MemoryCapture {
                memory_type: "semantic".to_owned(),
                authority: "human_asserted".to_owned(),
                origin_actor: "user:owner".to_owned(),
                captured_by: "agent:hermes".to_owned(),
                interpreted_by: None,
                confirmed_by: None,
                owner_id: "user:owner".to_owned(),
                scope: "project/brain-mcp".to_owned(),
                title: "Güncel release kuralı".to_owned(),
                body: "Release unit test, gerçek MCP smoke, migration ve health kontrollerinden sonra yapılmalıdır.".to_owned(),
                context: None,
                why_it_matters: Some("Önceki kural eksik release güvencesi sağlıyordu.".to_owned()),
                provenance: Some("direct-user-statement".to_owned()),
                confidence: Some(1.0),
                freshness_at: None,
                importance: 0.9,
                pinned: false,
                expires_at: None,
            })
            .expect("replacement");

        store
            .record_memory_relation(
                &replacement.memory_id,
                &old.memory_id,
                "supersedes",
                "Güncel kural unit test dışında migration, protocol ve health gate'lerini de zorunlu kılar.",
                "user:owner",
            )
            .expect("supersede old memory");

        let connection = rusqlite::Connection::open(&store.database_path).expect("database");
        let old_after = read_memory_item(&connection, &old.memory_id)
            .expect("read old")
            .expect("old is preserved");
        let replacement_after = read_memory_item(&connection, &replacement.memory_id)
            .expect("read replacement")
            .expect("replacement exists");
        assert_eq!(old_after.status, "superseded");
        assert_eq!(old_after.revision, 2);
        assert_eq!(replacement_after.status, "active");
        assert_eq!(replacement_after.revision, 1);
        let lifecycle_events: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM memory_events
                 WHERE memory_id = ?1 AND event_type = 'superseded'",
                [&old.memory_id],
                |row| row.get(0),
            )
            .expect("superseded event");
        assert_eq!(lifecycle_events, 1);
    }

    #[test]
    fn archive_requires_user_authority_for_pinned_human_memory_and_never_deletes_it() {
        let state = tempdir().expect("native graph state");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let memory = store
            .capture_memory(MemoryCapture {
                memory_type: "semantic".to_owned(),
                authority: "human_asserted".to_owned(),
                origin_actor: "user:owner".to_owned(),
                captured_by: "agent:hermes".to_owned(),
                interpreted_by: None,
                confirmed_by: None,
                owner_id: "user:owner".to_owned(),
                scope: "shared".to_owned(),
                title: "Pinli insan belleği".to_owned(),
                body: "Bu kayıt yalnız kullanıcı kararıyla arşivlenebilir.".to_owned(),
                context: None,
                why_it_matters: None,
                provenance: Some("direct-user-statement".to_owned()),
                confidence: Some(1.0),
                freshness_at: None,
                importance: 0.9,
                pinned: true,
                expires_at: None,
            })
            .expect("memory");

        let denied = store
            .archive_memory(
                &memory.memory_id,
                "agent:hermes",
                "Ajan artık gerekli olmadığını düşündü.",
            )
            .expect_err("agent must not archive pinned human memory");
        assert_eq!(denied.kind(), io::ErrorKind::PermissionDenied);

        let archived = store
            .archive_memory(
                &memory.memory_id,
                "user:owner",
                "Kullanıcı bu bilginin default recall'dan çıkarılmasını istedi.",
            )
            .expect("user archive");
        assert_eq!(archived.status, "archived");
        assert_eq!(archived.revision, 2);

        let connection = rusqlite::Connection::open(&store.database_path).expect("database");
        let item_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM memory_items WHERE memory_id = ?1",
                [&memory.memory_id],
                |row| row.get(0),
            )
            .expect("memory row");
        let search_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM memory_search WHERE memory_id = ?1",
                [&memory.memory_id],
                |row| row.get(0),
            )
            .expect("search row");
        let archive_events: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM memory_events
                 WHERE memory_id = ?1 AND event_type = 'archived'",
                [&memory.memory_id],
                |row| row.get(0),
            )
            .expect("archive event");
        assert_eq!(item_count, 1);
        assert_eq!(search_count, 1);
        assert_eq!(archive_events, 1);
    }

    #[test]
    fn import_maps_english_and_range_confidence_levels_to_bounded_native_values() {
        for (value, expected) in [("high", 0.9), ("orta | yuksek", 0.75)] {
            let source = tempdir().expect("source vault");
            let state = tempdir().expect("native graph state");
            std::fs::write(
                source.path().join("Brain.md"),
                format!("---\nprovenance: user-confirmed\nconfidence: {value}\n---\n# Brain\n"),
            )
            .expect("note");
            let store = NativeGraphStore::open(state.path()).expect("open store");
            store.import_markdown(source.path()).expect("import");
            let connection = rusqlite::Connection::open(&store.database_path).expect("database");
            let confidence: f64 = connection
                .query_row("SELECT confidence FROM node_provenance", [], |row| {
                    row.get(0)
                })
                .expect("confidence");
            assert_eq!(confidence, expected);
        }
    }

    #[test]
    fn import_maps_turkish_confidence_levels_to_bounded_native_values() {
        let source = tempdir().expect("source vault");
        let state = tempdir().expect("native graph state");
        std::fs::write(
            source.path().join("Brain.md"),
            "---\nprovenance: user-confirmed\nconfidence: yuksek\n---\n# Brain\n",
        )
        .expect("note");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        store.import_markdown(source.path()).expect("import");
        let connection = rusqlite::Connection::open(&store.database_path).expect("database");
        let confidence: f64 = connection
            .query_row(
                "SELECT confidence FROM node_provenance WHERE source_path = 'Brain.md'",
                [],
                |row| row.get(0),
            )
            .expect("confidence");
        assert_eq!(confidence, 0.9);
    }

    #[test]
    fn import_rejects_invalid_confidence_instead_of_silently_discarding_it() {
        let source = tempdir().expect("source vault");
        let state = tempdir().expect("native graph state");
        std::fs::write(
            source.path().join("Brain.md"),
            "---\nconfidence: 1.2\n---\n# Brain\n",
        )
        .expect("note");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        let error = store
            .import_markdown(source.path())
            .expect_err("invalid confidence");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn import_normalizes_provenance_and_confidence() {
        let source = tempdir().expect("source vault");
        let state = tempdir().expect("native graph state");
        std::fs::write(
            source.path().join("Brain.md"),
            "---\nprovenance: user-confirmed\nconfidence: 0.9\n---\n# Brain\n",
        )
        .expect("note");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        store.import_markdown(source.path()).expect("import");
        let connection = rusqlite::Connection::open(&store.database_path).expect("database");
        let metadata: (String, f64) = connection
            .query_row(
                "SELECT provenance, confidence FROM node_provenance WHERE source_path = 'Brain.md'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("native provenance");
        assert_eq!(metadata.0, "user-confirmed");
        assert_eq!(metadata.1, 0.9);
    }

    #[test]
    fn layout_proposal_requires_confirmation_and_applies_with_revision_and_audit() {
        let source = tempdir().expect("source vault");
        let state = tempdir().expect("native graph state");
        std::fs::write(
            source.path().join("Brain.md"),
            "---\nbrain_id: brain-root\n---\n# Beyin\n",
        )
        .expect("note");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        store.import_markdown(source.path()).expect("import");

        let proposal = store
            .propose_layout(
                "global",
                2,
                0,
                vec![super::LayoutPosition {
                    brain_id: "brain-root".to_owned(),
                    x: 12.5,
                    y: -4.0,
                    z: 0.0,
                    pinned: true,
                }],
            )
            .expect("proposal");
        assert_eq!(
            store.layout_profile("global", 2).expect("layout").revision,
            0
        );
        assert!(store.apply_layout_proposal(&proposal.id, false).is_err());

        let applied = store
            .apply_layout_proposal(&proposal.id, true)
            .expect("confirmed apply");
        assert_eq!(applied.revision, 1);
        assert_eq!(applied.positions[0].brain_id, "brain-root");
        assert_eq!(store.layout_timeline(10).expect("timeline").len(), 1);
        let checkpoint = store.layout_checkpoint("global", 2).expect("checkpoint");
        assert!(checkpoint.contains("brain-root"));
        assert!(checkpoint.contains("revision: 1"));
    }

    #[test]
    fn layout_proposal_rejects_stale_revision() {
        let source = tempdir().expect("source vault");
        let state = tempdir().expect("native graph state");
        std::fs::write(source.path().join("Brain.md"), "# Beyin\n").expect("note");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        store.import_markdown(source.path()).expect("import");
        let position = super::LayoutPosition {
            brain_id: "path:Brain.md".to_owned(),
            x: 1.0,
            y: 2.0,
            z: 0.0,
            pinned: false,
        };
        let first = store
            .propose_layout("global", 2, 0, vec![position.clone()])
            .expect("first proposal");
        store
            .apply_layout_proposal(&first.id, true)
            .expect("first apply");
        let stale = store
            .propose_layout("global", 2, 0, vec![position])
            .expect("stale proposal");
        let error = store
            .apply_layout_proposal(&stale.id, true)
            .expect_err("stale revision must fail");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn import_preserves_unresolved_links_for_graph_health() {
        let source = tempdir().expect("source vault");
        let state = tempdir().expect("native graph state");
        std::fs::write(
            source.path().join("Brain.md"),
            "# Brain\n[[Missing Note]]\n",
        )
        .expect("note");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        store.import_markdown(source.path()).expect("import");
        let snapshot = store.snapshot().expect("snapshot");
        assert_eq!(snapshot.unresolved_links.len(), 1);
        assert_eq!(snapshot.unresolved_links[0].source_path, "Brain.md");
        assert_eq!(
            snapshot.unresolved_links[0].target_reference,
            "Missing Note"
        );
    }

    #[test]
    fn import_preserves_confidence_without_requiring_provenance() {
        let source = tempdir().expect("source vault");
        let state = tempdir().expect("native graph state");
        std::fs::write(
            source.path().join("Brain.md"),
            "---\nconfidence: yuksek\n---\n# Brain\n",
        )
        .expect("note");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        store.import_markdown(source.path()).expect("import");
        let snapshot = store.snapshot().expect("snapshot");
        let node = snapshot
            .nodes
            .iter()
            .find(|node| node.path == "Brain.md")
            .expect("node");
        assert_eq!(node.provenance, None);
        assert_eq!(node.confidence, Some(0.9));
    }

    #[test]
    fn import_normalizes_markdown_headings_with_levels_and_order() {
        let source = tempdir().expect("source vault");
        let state = tempdir().expect("native graph state");
        std::fs::write(
            source.path().join("Brain.md"),
            "# Brain\n## Kararlar\n### Detay\n",
        )
        .expect("note");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        store.import_markdown(source.path()).expect("import");
        let connection = rusqlite::Connection::open(&store.database_path).expect("database");
        let headings = connection
            .prepare("SELECT level, heading FROM node_headings WHERE source_path = 'Brain.md' ORDER BY position")
            .expect("query")
            .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))
            .expect("headings")
            .collect::<Result<Vec<_>, _>>()
            .expect("rows");
        assert_eq!(
            headings,
            vec![
                (1, "Brain".to_owned()),
                (2, "Kararlar".to_owned()),
                (3, "Detay".to_owned())
            ]
        );
    }

    #[test]
    fn import_normalizes_aliases_and_tags_into_native_relation_tables() {
        let source = tempdir().expect("source vault");
        let state = tempdir().expect("native graph state");
        std::fs::write(
            source.path().join("Brain.md"),
            "---\naliases: [Beyin, Brain Engine]\ntags: [memory, graph]\n---\n# Brain\n",
        )
        .expect("note");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        store.import_markdown(source.path()).expect("import");
        let connection = rusqlite::Connection::open(&store.database_path).expect("database");
        let aliases: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM node_aliases WHERE source_path = 'Brain.md'",
                [],
                |row| row.get(0),
            )
            .expect("alias count");
        let tags: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM node_tags WHERE source_path = 'Brain.md'",
                [],
                |row| row.get(0),
            )
            .expect("tag count");
        assert_eq!(aliases, 2);
        assert_eq!(tags, 2);
    }

    #[test]
    fn explicit_brain_id_survives_a_markdown_path_rename() {
        let source = tempdir().expect("source vault");
        let state = tempdir().expect("native graph state");
        let old_path = source.path().join("Old.md");
        std::fs::write(&old_path, "---\nbrain_id: node-001\n---\n# Stable Node\n").expect("note");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        store.import_markdown(source.path()).expect("first import");
        let original = store
            .canonical_id_for_path("Old.md")
            .expect("canonical id")
            .expect("present");

        std::fs::rename(&old_path, source.path().join("Renamed.md")).expect("rename");
        store.import_markdown(source.path()).expect("second import");
        assert_eq!(
            store
                .canonical_id_for_path("Renamed.md")
                .expect("canonical id"),
            Some(original)
        );
    }

    #[test]
    fn import_persists_frontmatter_aliases_tags_and_updated_metadata() {
        let source = tempdir().expect("source vault");
        let state = tempdir().expect("native graph state");
        std::fs::write(
            source.path().join("Brain.md"),
            "---\naliases: [Beyin Motoru, Brain Engine]\ntags:\n  - memory\n  - graph\nupdated: 2026-07-28\n---\n# Brain\n",
        )
        .expect("note");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        store.import_markdown(source.path()).expect("import");

        let node = store.snapshot().expect("snapshot").nodes.remove(0);
        assert_eq!(node.aliases, vec!["Beyin Motoru", "Brain Engine"]);
        assert_eq!(node.tags, vec!["memory", "graph"]);
        assert_eq!(node.updated.as_deref(), Some("2026-07-28"));
    }

    #[test]
    fn native_search_finds_markdown_title_and_body_from_sqlite_fts() {
        let source = tempdir().expect("source vault");
        let state = tempdir().expect("native graph state");
        std::fs::write(
            source.path().join("Kararlar.md"),
            "# Mimari Kararlar\nNative SQLite atomik geçişin kanonik kaynağıdır.\n",
        )
        .expect("note");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        store.import_markdown(source.path()).expect("import");

        let results = store.search("atomik geçişin", 10).expect("search");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].path, "Kararlar.md");
        assert_eq!(results[0].title, "Mimari Kararlar");
    }

    #[test]
    fn snapshot_contains_native_nodes_and_edges() {
        let source = tempdir().expect("source vault");
        let state = tempdir().expect("native graph state");
        std::fs::write(source.path().join("A.md"), "# A\n[[B]]\n").expect("A note");
        std::fs::write(source.path().join("B.md"), "# B\n").expect("B note");
        let store = NativeGraphStore::open(state.path()).expect("open store");
        store.import_markdown(source.path()).expect("import");

        let snapshot = store.snapshot().expect("snapshot");
        assert_eq!(snapshot.nodes.len(), 2);
        assert_eq!(snapshot.edges, vec![("A.md".to_owned(), "B.md".to_owned())]);
    }

    #[test]
    fn import_creates_nodes_and_resolved_edges_in_sqlite() {
        let source = tempdir().expect("source vault");
        let state = tempdir().expect("native graph state");
        std::fs::write(source.path().join("A.md"), "# A\n[[B]]\n").expect("A note");
        std::fs::write(source.path().join("B.md"), "# B\n").expect("B note");

        let store = NativeGraphStore::open(state.path()).expect("open native graph store");
        let result = store
            .import_markdown(source.path())
            .expect("import markdown");

        assert_eq!(result.nodes, 2);
        assert_eq!(result.resolved_edges, 1);
        assert_eq!(
            store.neighbors("B.md").expect("neighbors").inbound,
            vec!["A.md"]
        );
    }
}
