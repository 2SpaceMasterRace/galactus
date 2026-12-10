"""Atomic artifact directories, bounded Arrow batches and a durable DuckDB catalog."""

import fcntl
import json
import os
import re
import shutil
import threading
import time
import uuid
from collections.abc import Generator, Iterator, Sequence
from contextlib import contextmanager
from hashlib import file_digest
from pathlib import Path
from typing import Self, cast

lazy import duckdb
lazy import pyarrow as pa
lazy import pyarrow.parquet as pq

from galactus._convert import _canonical, _converter, canonical, identity
from galactus.errors import ArtifactNotFound, ConfigError, StageError

__all__: list[str] = []


def _digest(path: Path) -> str:
    with path.open("rb") as stream:
        return file_digest(stream, "sha256").hexdigest()


class _Rows:
    def __init__(self, path: Path) -> None:
        self._converter = _converter()
        self._schema = pa.schema([("id", pa.string()), ("payload", pa.string())])
        self._writer = pq.ParquetWriter(path, self._schema, compression="zstd")
        self._ids: list[str] = []
        self._payloads: list[str] = []
        self._bytes = 0
        self.count = 0

    def write(self, identifier: str, value: object) -> None:
        payload = _canonical(value, self._converter)
        self._ids.append(identifier)
        self._payloads.append(payload)
        self._bytes += len(payload.encode())
        self.count += 1
        # Bound each Arrow batch by both record count and serialized bytes.
        if len(self._ids) >= 128 or self._bytes >= 1_000_000:
            self.flush()

    def flush(self) -> None:
        if self._ids:
            batch = pa.Table.from_arrays(
                [pa.array(self._ids), pa.array(self._payloads)], schema=self._schema
            )
            self._writer.write_table(batch)
            self._ids.clear()
            self._payloads.clear()
            self._bytes = 0

    def close(self) -> None:
        self.flush()
        self._writer.close()

    def __enter__(self) -> Self:
        return self

    def __exit__(self, *_: object) -> None:
        self.close()


class _Store:
    def __init__(self, root: Path) -> None:
        self.root = root.resolve()
        self.artifacts = self.root / "artifacts"
        self.artifacts.mkdir(parents=True, exist_ok=True)
        self._file_lock = (self.root / "writer.lock").open("a")
        try:
            fcntl.flock(self._file_lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as error:
            self._file_lock.close()

            raise StageError(
                "store is already open; use its existing server or close the other process"
            ) from error
        self._lock = threading.RLock()
        self.changed = threading.Condition(self._lock)
        self.db = duckdb.connect(str(self.root / "catalog.duckdb"))
        self.db.execute("SET threads=1")
        self.db.execute("SET memory_limit='256MB'")
        self.db.execute(
            "CREATE TABLE IF NOT EXISTS runs (id VARCHAR PRIMARY KEY, name VARCHAR, status VARCHAR, config VARCHAR, started DOUBLE, finished DOUBLE, error VARCHAR)"
        )
        self.db.execute(
            "CREATE TABLE IF NOT EXISTS stages (run_id VARCHAR, artifact_id VARCHAR, operation VARCHAR, stats VARCHAR, ordinal BIGINT)"
        )
        self.db.execute(
            "CREATE TABLE IF NOT EXISTS events (seq BIGINT PRIMARY KEY, run_id VARCHAR, payload VARCHAR, created DOUBLE)"
        )
        self.db.execute(
            "CREATE TABLE IF NOT EXISTS benchmarks (id VARCHAR PRIMARY KEY, payload VARCHAR)"
        )
        self.db.execute(
            "CREATE TABLE IF NOT EXISTS metrics (run_id VARCHAR, stage VARCHAR, created DOUBLE, cpu_seconds DOUBLE, peak_rss_bytes BIGINT, cpu_percent DOUBLE)"
        )
        # A previous process cannot still own this store after we acquired its lock.
        self.db.execute(
            "UPDATE runs SET status='interrupted', finished=? WHERE status='running'",
            [time.time()],
        )
        for pending in self.artifacts.glob(".pending-*"):
            shutil.rmtree(pending)

    def query(
        self, sql: str, params: Sequence[object] = ()
    ) -> list[tuple[object, ...]]:
        with self._lock:
            return cast(
                "list[tuple[object, ...]]",
                self.db.execute(sql, list(params)).fetchall(),
            )

    def execute(self, sql: str, params: Sequence[object] = ()) -> None:
        with self._lock:
            self.db.execute(sql, list(params))

    def record_event(self, run_id: str, payload: str) -> int:
        with self._lock:
            row = self.db.execute(
                "SELECT coalesce(max(seq),0)+1 FROM events"
            ).fetchone()
            if row is None:
                raise StageError("could not allocate event sequence")
            seq = int(row[0])
            self.db.execute(
                "INSERT INTO events VALUES (?,?,?,?)",
                [seq, run_id, payload, time.time()],
            )
            self.changed.notify_all()
            return seq

    def path(self, identifier: str) -> Path:
        if not re.fullmatch(r"[a-f0-9]{64}", identifier):
            raise ArtifactNotFound("invalid artifact ID; use an ID returned by the SDK")
        return self.artifacts / identifier

    def manifest(self, identifier: str, *, verify: bool = True) -> dict[str, object]:
        path = self.path(identifier)
        try:
            raw = json.loads((path / "manifest.json").read_text())
            if not isinstance(raw, dict) or raw.get("id") != identifier:
                raise ValueError("manifest identity mismatch")
            checksums = raw["checksums"]
            if not isinstance(checksums, dict):
                raise TypeError("missing checksums")
            required = {
                "dataset": {"rows.parquet", "decisions.parquet"},
                "tokenizer": {"tokenizer.json"},
                "shards": {"rows.parquet", "segments.parquet"},
            }
            if (
                raw.get("kind") not in required
                or not required[raw["kind"]] <= checksums.keys()
            ):
                raise ValueError("manifest omits required artifact files")
            if (
                identity(
                    raw["operation"],
                    raw["version"],
                    {"backend": raw["backend"], "parameters": raw["parameters"]},
                    tuple(raw["inputs"]),
                )
                != identifier
            ):
                raise ValueError("manifest operation identity mismatch")
            for name, digest in checksums.items():
                if Path(name).name != name or name == "manifest.json":
                    raise ValueError("invalid artifact filename")
                if verify and _digest(path / name) != digest:
                    raise ValueError("checksum mismatch")
            if (
                verify
                and raw["kind"] in ("dataset", "shards")
                and pq.read_metadata(path / "rows.parquet").num_rows != raw["count"]
            ):
                raise ValueError("artifact row count mismatch")
            return cast("dict[str, object]", raw)
        except (OSError, ValueError, KeyError, TypeError) as error:
            raise ArtifactNotFound(
                f"artifact {identifier} is missing or corrupt; rerun its stage"
            ) from error

    @contextmanager
    def transaction(
        self, identifier: str, metadata: dict[str, object]
    ) -> Generator[Path]:
        destination = self.path(identifier)
        pending = self.artifacts / f".pending-{uuid.uuid4().hex}"
        pending.mkdir()
        try:
            yield pending
            checksums = {
                p.name: _digest(p) for p in sorted(pending.iterdir()) if p.is_file()
            }
            manifest = dict(metadata, id=identifier, checksums=checksums)
            (pending / "manifest.json").write_text(canonical(manifest))
            for file in pending.iterdir():
                with file.open("rb") as stream:
                    os.fsync(stream.fileno())
            self._fsync_directory(pending)
            if destination.exists():
                # Only the single writer owns this store; corrupt cache is quarantined.
                quarantine = self.root / f"corrupt-{identifier}-{uuid.uuid4().hex}"
                destination.rename(quarantine)
            pending.rename(destination)
            self._fsync_directory(self.artifacts)
        finally:
            if pending.exists():
                shutil.rmtree(pending)

    def _fsync_directory(self, path: Path) -> None:
        descriptor = os.open(path, os.O_RDONLY)
        try:
            os.fsync(descriptor)
        finally:
            os.close(descriptor)

    def rows(self, identifier: str, filename: str = "rows.parquet") -> Iterator[object]:
        self.manifest(identifier)
        path = self.path(identifier) / filename
        if not path.exists():
            return
        with pq.ParquetFile(path) as parquet:
            for batch in parquet.iter_batches(batch_size=64, columns=["payload"]):
                for payload in batch.column(0).to_pylist():
                    yield json.loads(payload)

    def page(
        self,
        identifier: str,
        *,
        filename: str = "rows.parquet",
        limit: int = 100,
        offset: int = 0,
        row_id: str | None = None,
    ) -> list[object]:
        self.manifest(identifier)
        if not 1 <= limit <= 500 or offset < 0:
            raise ConfigError("page limit must be 1..500 and offset nonnegative")
        path = self.path(identifier) / filename
        if not path.exists():
            return []
        # SQL is a fixed template. Paths and all filters are bound values.
        rows = self.query(
            "SELECT payload FROM read_parquet(?, file_row_number=true) WHERE (? IS NULL OR id=?) ORDER BY file_row_number LIMIT ? OFFSET ?",
            [str(path), row_id, row_id, limit, offset],
        )
        return [json.loads(str(row[0])) for row in rows]

    def close(self) -> None:
        with self._lock:
            self.db.close()
            fcntl.flock(self._file_lock, fcntl.LOCK_UN)
            self._file_lock.close()

    def preview(
        self,
        identifier: str,
        *,
        filename: str = "rows.parquet",
        limit: int = 100,
        offset: int = 0,
        row_id: str | None = None,
    ) -> list[dict[str, object]]:
        self.manifest(identifier, verify=False)
        if not 1 <= limit <= 500 or offset < 0:
            raise ConfigError("page limit must be 1..500 and offset nonnegative")
        path = self.path(identifier) / filename
        if not path.exists():
            return []
        values = self.query(
            """
            SELECT id,
                   substr(coalesce(json_extract_string(payload,'$.text'), json_extract_string(payload,'$.document.text'), ''),1,240),
                   length(coalesce(json_extract_string(payload,'$.text'), json_extract_string(payload,'$.document.text'), '')),
                   substr(coalesce(json_extract_string(payload,'$.source'), json_extract_string(payload,'$.document.source'), ''),1,512),
                   json_extract_string(payload,'$.decision.tag'),
                   json_array_length(json_extract(payload,'$.tokens')),
                   json_extract_string(payload,'$.sequence_id')
            FROM read_parquet(?, file_row_number=true)
            WHERE (? IS NULL OR id=?) ORDER BY file_row_number LIMIT ? OFFSET ?
            """,
            [str(path), row_id, row_id, limit, offset],
        )
        keys = (
            "id",
            "text_preview",
            "characters",
            "source",
            "decision",
            "token_count",
            "sequence_id",
        )
        return [dict(zip(keys, row, strict=True)) for row in values]
