#!/usr/bin/env python3
"""Real two-client stdio MCP smoke test for Brain native memory."""

import json
import os
import sqlite3
import subprocess
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

BINARY = Path(__file__).resolve().parents[1] / "target" / "release" / "brain-mcp"


class McpClient:
    def __init__(
        self,
        name: str,
        vault: Path,
        state: Path,
        actor: str | None = None,
        owner: str | None = None,
        scopes: tuple[str, ...] = (),
    ):
        env = os.environ.copy()
        for key in list(env):
            if key.startswith("BRAIN_") or key == "OBSIDIAN_VAULT_PATH":
                env.pop(key)
        env["OBSIDIAN_VAULT_PATH"] = str(vault)
        env["BRAIN_MCP_STATE_DIR"] = str(state)
        if actor is not None:
            env["BRAIN_MCP_ACTOR_ID"] = actor
            env["BRAIN_MCP_OWNER_ID"] = owner or ""
            env["BRAIN_MCP_ALLOWED_SCOPES"] = ",".join(scopes)
        self.proc = subprocess.Popen(
            [str(BINARY)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            bufsize=1,
            env=env,
        )
        self.next_id = 1
        self.request(
            "initialize",
            {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": name, "version": "1.0"},
            },
        )
        self.notify("notifications/initialized", {})

    def send(self, payload):
        self.proc.stdin.write(json.dumps(payload, ensure_ascii=False) + "\n")
        self.proc.stdin.flush()

    def notify(self, method, params):
        self.send({"jsonrpc": "2.0", "method": method, "params": params})

    def request(self, method, params):
        request_id = self.next_id
        self.next_id += 1
        self.send({"jsonrpc": "2.0", "id": request_id, "method": method, "params": params})
        while True:
            line = self.proc.stdout.readline()
            if not line:
                stderr = self.proc.stderr.read()
                raise RuntimeError(f"MCP process ended before response: {stderr}")
            message = json.loads(line)
            if message.get("id") == request_id:
                if "error" in message:
                    raise RuntimeError(message["error"])
                return message["result"]

    def call(self, name, arguments):
        result = self.request("tools/call", {"name": name, "arguments": arguments})
        if result.get("isError"):
            raise RuntimeError(result)
        return result.get("structuredContent") or result.get("structured_content")

    def expect_denied(self, name, arguments, contains="denied"):
        result = self.request("tools/call", {"name": name, "arguments": arguments})
        if not result.get("isError"):
            raise AssertionError(f"{name} unexpectedly succeeded: {result}")
        text = " ".join(block.get("text", "") for block in result.get("content", []))
        if contains.lower() not in text.lower():
            raise AssertionError(f"{name} failed for the wrong reason: {text}")
        return text

    def close(self):
        self.proc.stdin.close()
        self.proc.wait(timeout=5)
        if self.proc.returncode != 0:
            raise RuntimeError(self.proc.stderr.read())


def main():
    with tempfile.TemporaryDirectory(prefix="brain-memory-stdio-") as temporary:
        root = Path(temporary)
        vault = root / "Brain"
        state = root / "state"
        vault.mkdir()
        state.mkdir()
        (vault / "Beyin.md").write_text("# Beyin\n", encoding="utf-8")

        locked = McpClient("locked-smoke", vault, state)
        status = locked.call("brain_status", {})
        assert Path(status["root"]).resolve() == vault.resolve()
        locked.expect_denied(
            "brain_memory_capture",
            {
                "memory_type": "semantic",
                "authority": "human_confirmed",
                "origin_actor": "user:owner",
                "captured_by": "agent:fake",
                "confirmed_by": "user:fake",
                "owner_id": "user:owner",
                "scope": "project/brain-mcp",
                "title": "Spoofed canonical memory",
                "body": "A client-supplied user identifier is not proof of confirmation.",
                "importance": 1.0,
            },
        )
        locked.close()

        hermes = McpClient(
            "hermes-smoke",
            vault,
            state,
            actor="agent:hermes",
            owner="user:owner",
            scopes=("shared", "project/*", "session/hermes/*"),
        )
        tool_names = [tool["name"] for tool in hermes.request("tools/list", {})["tools"]]
        required = {
            "brain_memory_archive",
            "brain_memory_capture",
            "brain_memory_recall",
            "brain_memory_reinforce",
            "brain_memory_checkpoint",
            "brain_memory_maintain",
            "brain_memory_relate",
            "brain_memory_propose_promotion",
            "brain_memory_apply_promotion",
        }
        if not required.issubset(tool_names):
            raise AssertionError(f"missing tools: {sorted(required - set(tool_names))}")
        hermes_arguments = {
            "memory_type": "semantic",
            "authority": "agent_interpretation",
            "origin_actor": "user:owner",
            "captured_by": "agent:hermes",
            "interpreted_by": "agent:hermes",
            "owner_id": "user:owner",
            "scope": "project/brain-mcp",
            "title": "Ortak bellek istemciden bağımsızdır",
            "body": "Hermes ve OpenCode aynı Brain bellek store'unu kullanmalıdır.",
            "context": "İki ayrı agentic sistem arasında görev sürekliliği hedefleniyor.",
            "why_it_matters": "Bilgi tek bir ajanın oturumunda kaybolmamalıdır.",
            "provenance": "direct-user-statement-captured-as-agent-candidate",
            "confidence": 1.0,
            "importance": 0.95,
            "pinned": True,
        }
        for spoof in (
            {**hermes_arguments, "authority": "human_asserted"},
            {**hermes_arguments, "captured_by": "agent:opencode"},
            {**hermes_arguments, "owner_id": "user:other"},
            {**hermes_arguments, "scope": "session/opencode/private"},
        ):
            hermes.expect_denied("brain_memory_capture", spoof)

        hermes_capture = hermes.call("brain_memory_capture", hermes_arguments)
        hermes_id = hermes_capture["memory"]["memory_id"]
        assert hermes_capture["memory"]["status"] == "candidate"
        checkpoint = hermes.call("brain_memory_checkpoint", {"memory_id": hermes_id})["markdown"]
        assert "owner tarafından ifade edildi" in checkpoint
        assert "Hermes tarafından kayda dönüştürüldü" in checkpoint
        proposal = hermes.call(
            "brain_memory_propose_promotion",
            {
                "memory_id": hermes_id,
                "proposed_by": "agent:hermes",
                "reason": "Security smoke verifies that MCP cannot self-confirm it.",
            },
        )["proposal"]
        hermes.expect_denied(
            "brain_memory_apply_promotion",
            {
                "proposal_id": proposal["proposal_id"],
                "confirm": True,
                "confirmed_by": "user:fake",
            },
        )
        hermes.expect_denied(
            "brain_memory_recall",
            {
                "query": "Ortak bellek",
                "scopes": ["session/opencode/private"],
                "limit": 10,
                "now": "2026-07-29T12:00:00Z",
            },
        )
        hermes.close()

        other_owner = McpClient(
            "other-owner-smoke",
            vault,
            state,
            actor="agent:other",
            owner="user:other",
            scopes=("project/*",),
        )
        cross_owner_hits = other_owner.call(
            "brain_memory_recall",
            {
                "query": "Ortak bellek",
                "scopes": ["project/brain-mcp"],
                "limit": 10,
                "now": "2026-07-29T12:00:00Z",
            },
        )["hits"]
        assert cross_owner_hits == []
        other_owner.expect_denied(
            "brain_memory_checkpoint", {"memory_id": hermes_id}
        )
        other_owner.close()

        opencode = McpClient(
            "opencode-smoke",
            vault,
            state,
            actor="agent:opencode",
            owner="user:owner",
            scopes=("shared", "project/*", "session/opencode/*"),
        )
        first_recall = opencode.call(
            "brain_memory_recall",
            {
                "query": "Ortak bellek",
                "scopes": ["project/brain-mcp"],
                "limit": 10,
                "now": "2026-07-29T12:00:00Z",
            },
        )["hits"]
        assert first_recall[0]["memory"]["memory_id"] == hermes_id
        assert first_recall[0]["reasons"]["authority"] > 0

        opencode_capture = opencode.call(
            "brain_memory_capture",
            {
                "memory_type": "procedural",
                "authority": "agent_interpretation",
                "origin_actor": "agent:opencode",
                "captured_by": "agent:opencode",
                "interpreted_by": "agent:opencode",
                "owner_id": "user:owner",
                "scope": "project/brain-mcp",
                "title": "OpenCode ortak store gözlemi",
                "body": "OpenCode aynı SQLite store'dan Hermes'in kaydını geri çağırabildi.",
                "context": "Gerçek stdio MCP kabul testi.",
                "provenance": "repository-observation",
                "confidence": 0.8,
                "importance": 0.7,
            },
        )
        opencode_id = opencode_capture["memory"]["memory_id"]
        assert opencode_capture["memory"]["status"] == "candidate"
        opencode.call(
            "brain_memory_relate",
            {
                "source_memory_id": opencode_id,
                "target_memory_id": hermes_id,
                "relation": "used_in",
                "explanation": "OpenCode shared-store observation is used in the active Brain-MCP release acceptance.",
                "created_by": "agent:opencode",
            },
        )
        second_recall = opencode.call(
            "brain_memory_recall",
            {
                "query": "ortak store",
                "scopes": ["project/brain-mcp"],
                "limit": 10,
                "now": "2026-07-29T12:00:00Z",
                "actor_id": "agent:opencode",
                "active_scope": "project/brain-mcp",
                "anchor_memory_ids": [hermes_id],
            },
        )["hits"]
        opencode_hit = next(
            hit for hit in second_recall if hit["memory"]["memory_id"] == opencode_id
        )
        assert opencode_hit["reasons"]["graph_proximity"] > 0
        assert opencode_hit["reasons"]["actor"] > 0
        assert opencode_hit["reasons"]["same_scope"] > 0

        reinforcement_arguments = {
            "memory_id": opencode_id,
            "evidence_id": "stdio-successful-shared-recall-v1",
            "evidence_type": "successful_use",
            "actor_id": "agent:opencode",
            "provenance": "stdio-smoke",
            "reason": "OpenCode recalled the Hermes-created memory from the same store.",
            "strength": 0.8,
        }
        spoofed_feedback = dict(reinforcement_arguments)
        spoofed_feedback["evidence_id"] = "forged-direct-user-feedback"
        spoofed_feedback["evidence_type"] = "direct_user_feedback"
        opencode.expect_denied("brain_memory_reinforce", spoofed_feedback)
        reinforced = opencode.call("brain_memory_reinforce", reinforcement_arguments)[
            "reinforcement"
        ]
        duplicate = opencode.call("brain_memory_reinforce", reinforcement_arguments)[
            "reinforcement"
        ]
        assert reinforced["applied"] is True
        assert reinforced["memory"]["authority"] == "agent_interpretation"
        assert reinforced["memory"]["revision"] == 2
        assert duplicate["applied"] is False
        assert duplicate["memory"]["revision"] == 2

        archived = opencode.call(
            "brain_memory_archive",
            {
                "memory_id": opencode_id,
                "actor_id": "agent:opencode",
                "reason": "Lifecycle smoke: remove the agent candidate from default recall.",
            },
        )["memory"]
        assert archived["status"] == "archived"
        assert archived["revision"] == 3
        suppressed = opencode.call(
            "brain_memory_recall",
            {
                "query": "ortak store",
                "scopes": ["project/brain-mcp"],
                "limit": 10,
                "now": "2026-07-29T12:00:00Z",
            },
        )["hits"]
        assert all(hit["memory"]["memory_id"] != opencode_id for hit in suppressed)
        opencode.close()

        concurrent_state = root / "concurrent-state"
        concurrent_hermes = McpClient(
            "concurrent-hermes",
            vault,
            concurrent_state,
            actor="agent:hermes",
            owner="user:owner",
            scopes=("session/hermes/*",),
        )
        concurrent_opencode = McpClient(
            "concurrent-opencode",
            vault,
            concurrent_state,
            actor="agent:opencode",
            owner="user:owner",
            scopes=("session/opencode/*",),
        )

        def capture_batch(client, actor, scope, prefix):
            ids = []
            for index in range(20):
                captured = client.call(
                    "brain_memory_capture",
                    {
                        "memory_type": "episodic",
                        "authority": "agent_interpretation",
                        "origin_actor": actor,
                        "captured_by": actor,
                        "interpreted_by": actor,
                        "owner_id": "user:owner",
                        "scope": scope,
                        "title": f"{prefix} concurrent capture {index}",
                        "body": "Bounded SQLite lock handling must preserve every concurrent write.",
                        "provenance": "stdio-concurrency-acceptance",
                        "confidence": 0.7,
                        "importance": 0.3,
                        "pinned": False,
                    },
                )
                ids.append(captured["memory"]["memory_id"])
            return ids

        try:
            with ThreadPoolExecutor(max_workers=2) as executor:
                hermes_future = executor.submit(
                    capture_batch,
                    concurrent_hermes,
                    "agent:hermes",
                    "session/hermes/concurrency",
                    "Hermes",
                )
                opencode_future = executor.submit(
                    capture_batch,
                    concurrent_opencode,
                    "agent:opencode",
                    "session/opencode/concurrency",
                    "OpenCode",
                )
                concurrent_ids = hermes_future.result() + opencode_future.result()
        finally:
            concurrent_hermes.close()
            concurrent_opencode.close()
        assert len(concurrent_ids) == 40
        assert len(set(concurrent_ids)) == 40
        concurrent_database = concurrent_state / "native" / "brain.sqlite3"
        concurrent_connection = sqlite3.connect(concurrent_database)
        concurrent_memory_count = concurrent_connection.execute(
            "SELECT COUNT(*) FROM memory_items"
        ).fetchone()[0]
        concurrent_event_count = concurrent_connection.execute(
            "SELECT COUNT(*) FROM memory_events WHERE event_type = 'created'"
        ).fetchone()[0]
        concurrent_fts_count, concurrent_fts_distinct = concurrent_connection.execute(
            "SELECT COUNT(*), COUNT(DISTINCT memory_id) FROM memory_search"
        ).fetchone()
        concurrent_fk = concurrent_connection.execute("PRAGMA foreign_key_check").fetchall()
        concurrent_connection.close()
        assert concurrent_memory_count == 40
        assert concurrent_event_count == 40
        assert concurrent_fts_count == 40
        assert concurrent_fts_distinct == 40
        assert concurrent_fk == []

        database = state / "native" / "brain.sqlite3"
        connection = sqlite3.connect(database)
        version = connection.execute("PRAGMA user_version").fetchone()[0]
        count = connection.execute("SELECT COUNT(*) FROM memory_items").fetchone()[0]
        actors = [row[0] for row in connection.execute("SELECT captured_by FROM memory_items ORDER BY captured_by")]
        event_count = connection.execute("SELECT COUNT(*) FROM memory_events").fetchone()[0]
        proposal_count = connection.execute("SELECT COUNT(*) FROM memory_proposals").fetchone()[0]
        evidence_count = connection.execute("SELECT COUNT(*) FROM memory_evidence").fetchone()[0]
        connection.close()

        assert version == 10
        assert count == 2
        assert actors == ["agent:hermes", "agent:opencode"]
        assert event_count == 6
        assert proposal_count == 1
        assert evidence_count == 1

        print(
            json.dumps(
                {
                    "protocol": "stdio MCP",
                    "clients": [
                        "locked-smoke",
                        "hermes-smoke",
                        "opencode-smoke",
                        "other-owner-smoke",
                    ],
                    "schema_version": version,
                    "memory_count": count,
                    "event_count": event_count,
                    "proposal_count": proposal_count,
                    "evidence_count": evidence_count,
                    "actors": actors,
                    "default_deny_without_policy": True,
                    "direct_human_authority_spoof_denied": True,
                    "actor_owner_scope_spoof_denied": True,
                    "human_promotion_self_confirmation_denied": True,
                    "cross_owner_recall_isolated": True,
                    "cross_owner_checkpoint_denied": True,
                    "opencode_recalled_hermes_memory": True,
                    "human_readable_checkpoint": True,
                    "reinforcement_idempotent": True,
                    "archive_suppressed_default_recall": True,
                    "concurrent_writes": {
                        "memory_count": concurrent_memory_count,
                        "event_count": concurrent_event_count,
                        "fts_count": concurrent_fts_count,
                        "unique_ids": len(set(concurrent_ids)),
                    },
                    "contextual_recall_reasons": [
                        "graph_proximity",
                        "actor",
                        "same_scope",
                    ],
                    "tool_count": len(tool_names),
                },
                ensure_ascii=False,
                indent=2,
            )
        )


if __name__ == "__main__":
    main()
