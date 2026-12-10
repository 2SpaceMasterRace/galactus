"""Disk-backed forward and reverse provenance, scoped to artifact ancestry."""

from typing import cast

import attrs

from galactus._convert import _converter, decode_document
from galactus.client import ServiceClient
from galactus.errors import ArtifactNotFound, ConfigError
from galactus.types import DocId, Document, Dropped, Kept, PackedSeq, ShardsRef

__all__ = ["LineageClient", "TraceRecord"]


@attrs.frozen(slots=True, kw_only=True)
class TraceRecord:
    """One document decision inside an immutable artifact."""

    # Invariant: document and decision originate from the same persisted row.
    artifact_id: str
    operation: str
    document: Document
    decision: Kept | Dropped


class LineageClient:
    """Query provenance without loading complete document datasets into memory."""

    def __init__(self, service: ServiceClient) -> None:
        self._store = service._store

    def ancestors(self, artifact_id: str) -> tuple[str, ...]:
        """Return a deterministic dependency-first traversal, including the artifact."""
        visited: set[str] = set()
        result: list[str] = []
        pending: list[tuple[str, bool]] = [(artifact_id, False)]
        while pending:
            current, expanded = pending.pop()
            if expanded:
                result.append(current)
            elif current not in visited:
                visited.add(current)
                metadata = self._store.manifest(current, verify=False)
                pending.append((current, True))
                pending.extend(
                    (str(parent), False)
                    for parent in reversed(cast("list[str]", metadata["inputs"]))
                )
        return tuple(result)

    def sequence(self, shards: ShardsRef, index: int) -> PackedSeq:
        """Fetch one packed sequence; empty shards have no valid sequence index."""
        if not 0 <= index < shards.count:
            raise ArtifactNotFound("sequence index is outside this artifact")
        rows = self._store.page(shards.id, row_id=f"{shards.id}:{index}", limit=1)
        if not rows:
            raise ArtifactNotFound("sequence is missing; rerun pack")
        return _converter().structure(rows[0], PackedSeq)

    def document(
        self, doc_id: DocId, artifact_id: str, *, limit: int = 100, offset: int = 0
    ) -> tuple[TraceRecord, ...]:
        """Trace a document through the given artifact's ancestors, including drops."""
        if not 1 <= limit <= 500 or offset < 0:
            raise ConfigError("lineage limit must be 1..500 and offset nonnegative")
        results: list[TraceRecord] = []
        skipped = 0
        for identifier in self.ancestors(artifact_id):
            metadata = self._store.manifest(identifier, verify=False)
            # Repeated IDs from mix input occurrences remain separate decisions.
            rows = self._store.page(
                identifier, filename="decisions.parquet", row_id=doc_id, limit=500
            )
            for row in rows:
                if skipped < offset:
                    skipped += 1
                    continue
                record = cast("dict[str, object]", row)
                raw = dict(cast("dict[str, object]", record["decision"]))
                decision_type = Kept if raw.pop("tag") == "kept" else Dropped
                decision = _converter().structure(raw, decision_type)
                results.append(
                    TraceRecord(
                        artifact_id=identifier,
                        operation=str(metadata["operation"]),
                        document=decode_document(record["document"]),
                        decision=decision,
                    )
                )
                if len(results) == limit:
                    return tuple(results)
        return tuple(results)

    def references(
        self, doc_id: DocId, artifact_id: str, *, limit: int = 100, offset: int = 0
    ) -> tuple[str, ...]:
        """List packed sequence backlinks for a document, paginated on disk."""
        rows = self._store.page(
            artifact_id,
            filename="segments.parquet",
            row_id=doc_id,
            limit=limit,
            offset=offset,
        )
        return tuple(str(cast("dict[str, object]", row)["sequence_id"]) for row in rows)

    def runs(self, artifact_id: str) -> tuple[str, ...]:
        """Return run backlinks, including runs that reused the cached artifact."""
        self._store.manifest(artifact_id, verify=False)
        return tuple(
            str(row[0])
            for row in self._store.query(
                "SELECT DISTINCT run_id FROM stages WHERE artifact_id=? ORDER BY run_id",
                [artifact_id],
            )
        )

    def cluster(
        self, artifact_id: str, cluster_id: str, *, limit: int = 100, offset: int = 0
    ) -> tuple[DocId, ...]:
        """List cluster members using a parameterized DuckDB JSON predicate."""
        if not 1 <= limit <= 500 or offset < 0:
            raise ConfigError("cluster limit must be 1..500 and offset nonnegative")
        self._store.manifest(artifact_id)
        path = self._store.path(artifact_id) / "decisions.parquet"
        if not path.exists():
            return ()
        rows = self._store.query(
            "SELECT id FROM read_parquet(?) WHERE json_extract_string(payload,'$.decision.cluster')=? ORDER BY id LIMIT ? OFFSET ?",
            [str(path), cluster_id, limit, offset],
        )
        return tuple(DocId(str(row[0])) for row in rows)
