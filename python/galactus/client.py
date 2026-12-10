"""Composable asynchronous SDK; explicit reference mode and durable stage outputs."""

import json
import logging
import re
import resource
import sys
import time
import uuid
from collections.abc import Callable, Generator, Iterator
from concurrent.futures import Future
from contextlib import closing, contextmanager
from hashlib import sha256
from pathlib import Path
from typing import Literal, Self, cast

import attrs

from galactus._backend import _load_native
from galactus._convert import _converter, canonical, identity
from galactus._ingest import _extract, _fingerprint
from galactus._monitor import _Monitor
from galactus._reference import bpe
from galactus._reference.dedup import deduplicate, exact
from galactus._reference.pack import pack as reference_pack
from galactus._store import _digest, _Rows, _Store
from galactus.errors import (
    ArtifactNotFound,
    ConfigError,
    GalactusError,
    StageError,
)
from galactus.events import EventStream, _RecordedBus
from galactus.executor import LocalExecutor
from galactus.ops import Scorer, compile_predicate
from galactus.types import (
    ArtifactId,
    BPEParams,
    DatasetId,
    DatasetRef,
    Document,
    Dropped,
    Event,
    Kept,
    MinHashParams,
    PackParams,
    Progress,
    RunFailed,
    RunId,
    Sample,
    ShardsRef,
    Source,
    StageFinished,
    StageStarted,
    StageStats,
    TokenizerRef,
)

__all__ = ["DataClient", "ServiceClient"]

type _Ref = DatasetRef | TokenizerRef | ShardsRef
type _DecisionStream = Iterator[tuple[Document, Kept | Dropped]]


def _metrics() -> dict[str, int | float]:
    usage = resource.getrusage(resource.RUSAGE_SELF)
    # ru_maxrss is bytes on macOS and KiB on Linux; it is a process lifetime peak.
    return {
        "rss_bytes": usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024),
        "cpu_seconds": usage.ru_utime + usage.ru_stime,
    }


def _word_ngrams(text: str, size: int) -> frozenset[str]:
    words = re.findall(r"\w+", text.casefold())
    return frozenset(
        "\x1f".join(words[i : i + size]) for i in range(len(words) - size + 1)
    )


def _resolve[T](value: T | Future[T]) -> T:
    return cast("T", value.result()) if isinstance(value, Future) else value


class DataClient:
    """A run-scoped client; every operation returns a standard Future."""

    def __init__(self, service: ServiceClient, run_id: RunId) -> None:
        self._service = service
        self.id = run_id
        self._futures: list[Future[object]] = []
        self._closed = False

    def _submit[T](self, function: Callable[[], T]) -> Future[T]:
        if self._closed:
            raise ConfigError("run is closed; open a new service.run() context")

        def execute() -> T:
            try:
                return function()
            except Exception as error:
                # Catch at the executor boundary to record unexpected bugs, then preserve cause.
                self._service._emit(
                    RunFailed(run_id=self.id, stage="pipeline", message=str(error))
                )
                if isinstance(error, GalactusError):
                    raise
                raise StageError(
                    "pipeline failed; inspect the chained exception and input data"
                ) from error

        future = self._service._executor.submit(execute)
        self._futures.append(cast("Future[object]", future))
        return future

    def _bounded(self, documents: Iterator[Document]) -> Iterator[Document]:
        size = 0
        for count, document in enumerate(documents, 1):
            size += len(document.text.encode())
            if count > 50_000 or size > self._service.reference_max_bytes:
                raise ConfigError(
                    "reference corpus budget exceeded; reduce input or integrate the Rust core"
                )
            yield document

    def _stage(
        self,
        name: str,
        params: object,
        inputs: tuple[str, ...],
        kind: str,
        build: Callable[[Path, str], dict[str, object]],
    ) -> _Ref:
        with _Monitor(self._service._store, self.id, name):
            return self._execute_stage(name, params, inputs, kind, build)

    def _execute_stage(
        self,
        name: str,
        params: object,
        inputs: tuple[str, ...],
        kind: str,
        build: Callable[[Path, str], dict[str, object]],
    ) -> _Ref:
        store = self._service._store
        # Backend identity prevents silently sharing caches across unverified implementations.
        identifier = identity(
            name, "1", {"backend": self._service.backend, "parameters": params}, inputs
        )
        self._service._emit(
            StageStarted(run_id=self.id, stage=name, artifact_id=identifier)
        )
        started = time.perf_counter()
        hit = False
        try:
            metadata = store.manifest(identifier)
            hit = True
        except ArtifactNotFound:
            metadata = {
                "operation": name,
                "version": "1",
                "parameters": params,
                "inputs": inputs,
                "kind": kind,
                "backend": self._service.backend,
            }
            with store.transaction(identifier, metadata) as path:
                metadata.update(build(path, identifier))
        raw_stats = cast("dict[str, object]", metadata.get("stats", {}))
        stats = StageStats(
            processed=int(str(raw_stats.get("processed", 0))),
            kept=int(str(raw_stats.get("kept", 0))),
            dropped=int(str(raw_stats.get("dropped", 0))),
            tokens=int(str(raw_stats.get("tokens", 0))),
            sequences=int(str(raw_stats.get("sequences", 0))),
            elapsed_seconds=time.perf_counter() - started,
            cache_hit=hit,
            rss_bytes=int(_metrics()["rss_bytes"]),
            cpu_seconds=float(_metrics()["cpu_seconds"]),
        )
        store.execute(
            "INSERT INTO stages SELECT ?,?,?,?,coalesce(max(ordinal),0)+1 FROM stages WHERE run_id=?",
            [self.id, identifier, name, canonical(stats), self.id],
        )
        self._service._emit(
            StageFinished(
                run_id=self.id, stage=name, artifact_id=identifier, stats=stats
            )
        )
        count = int(str(metadata["count"]))
        if kind == "dataset":
            return DatasetRef(
                id=DatasetId(identifier),
                count=count,
                tokenized=bool(metadata.get("tokenized", False)),
            )
        if kind == "tokenizer":
            return TokenizerRef(id=ArtifactId(identifier), vocab_size=count)
        return ShardsRef(
            id=ArtifactId(identifier),
            count=count,
            sequence_length=int(str(metadata["sequence_length"])),
        )

    def _write_documents(
        self,
        path: Path,
        stage: str,
        decisions: _DecisionStream,
        *,
        tokenized: bool = False,
    ) -> dict[str, object]:
        processed = kept = tokens = 0
        started = time.perf_counter()
        with (
            _Rows(path / "rows.parquet") as output,
            _Rows(path / "decisions.parquet") as lineage,
        ):
            for document, decision in decisions:
                processed += 1
                if isinstance(decision, Kept):
                    kept += 1
                    tokens += len(document.tokens)
                    output.write(str(document.id), document)
                lineage.write(
                    str(document.id), {"document": document, "decision": decision}
                )
                if processed <= 3:
                    self._service._emit(
                        Sample(
                            run_id=self.id,
                            stage=stage,
                            doc_id=document.id,
                            text=document.text[:240],
                            decision=decision,
                        )
                    )
                if processed % 128 == 0:
                    output.flush()
                    lineage.flush()
                    self._service._emit(
                        Progress(
                            run_id=self.id,
                            stage=stage,
                            stats=StageStats(
                                processed=processed,
                                kept=kept,
                                dropped=processed - kept,
                                tokens=tokens,
                                elapsed_seconds=time.perf_counter() - started,
                            ),
                        )
                    )
        return {
            "count": kept,
            "tokenized": tokenized,
            "stats": {
                "processed": processed,
                "kept": kept,
                "dropped": processed - kept,
                "tokens": tokens,
            },
        }

    def ingest(self, source: Source) -> Future[DatasetRef]:
        """Ingest a local source with content-sensitive identity and duplicate-ID rejection.

        Examples:
            Empty files produce a dataset with count zero.
        """

        def operation() -> DatasetRef:
            digest = _fingerprint(source)
            params = {
                "source": attrs.evolve(source, path=str(Path(source.path).resolve())),
                "sha256": digest,
            }
            return cast(
                "DatasetRef",
                self._stage(
                    "ingest",
                    params,
                    (),
                    "dataset",
                    lambda path, _id: self._write_documents(
                        path, "ingest", ((d, Kept()) for d in _extract(source, digest))
                    ),
                ),
            )

        return self._submit(operation)

    def exact_dedup(self, ds: DatasetRef | Future[DatasetRef]) -> Future[DatasetRef]:
        """Keep the first byte-identical text; empty input remains empty."""

        def operation() -> DatasetRef:
            dataset = _resolve(ds)
            documents = self._service.documents(dataset)
            decisions = (
                self._service._native.exact(documents)
                if self._service._native is not None
                else exact(self._bounded(documents))
            )
            return cast(
                "DatasetRef",
                self._stage(
                    "exact_dedup",
                    {},
                    (dataset.id,),
                    "dataset",
                    lambda path, _id: self._write_documents(
                        path, "exact_dedup", decisions, tokenized=dataset.tokenized
                    ),
                ),
            )

        return self._submit(operation)

    def dedup(
        self, ds: DatasetRef | Future[DatasetRef], params: MinHashParams
    ) -> Future[DatasetRef]:
        """Remove verified MinHash connected-component duplicates, including exact ones."""

        def operation() -> DatasetRef:
            dataset = _resolve(ds)

            def build(path: Path, _id: str) -> dict[str, object]:
                documents = self._service.documents(dataset)
                decisions = (
                    self._service._native.deduplicate(documents, params)
                    if self._service._native is not None
                    else deduplicate(self._bounded(documents), params)
                )
                return self._write_documents(
                    path, "dedup", decisions, tokenized=dataset.tokenized
                )

            return cast(
                "DatasetRef",
                self._stage("dedup", params, (dataset.id,), "dataset", build),
            )

        return self._submit(operation)

    def score(
        self, ds: DatasetRef | Future[DatasetRef], scorers: frozendict[str, Scorer]
    ) -> Future[DatasetRef]:
        """Apply frozen, versioned scorers; an empty mapping preserves all documents."""
        if not isinstance(scorers, frozendict):
            raise ConfigError("scorers must be supplied as a frozendict")
        configs = {}
        for name, scorer in scorers.items():
            if (
                not attrs.has(type(scorer))
                or getattr(type(scorer).__setattr__, "__name__", "")
                != "_frozen_setattrs"
            ):
                raise ConfigError(
                    "cacheable scorers must be frozen attrs instances with an explicit version"
                )
            version = getattr(scorer, "version", None)
            if not isinstance(version, str) or not version:
                raise ConfigError(
                    "scorer requires a nonempty version string for cache invalidation"
                )
            configs[name] = {
                "class": f"{type(scorer).__module__}.{type(scorer).__qualname__}",
                "state": scorer,
            }

        def operation() -> DatasetRef:
            dataset = _resolve(ds)

            def decisions() -> _DecisionStream:
                for doc in self._service.documents(dataset):
                    scores = dict(doc.scores)
                    scores.update(
                        {
                            name: float(scorer(doc))
                            for name, scorer in sorted(scorers.items())
                        }
                    )
                    yield (
                        attrs.evolve(doc, scores=frozendict(scores)),
                        Kept(reason="scored"),
                    )

            return cast(
                "DatasetRef",
                self._stage(
                    "score",
                    configs,
                    (dataset.id,),
                    "dataset",
                    lambda path, _id: self._write_documents(
                        path, "score", decisions(), tokenized=dataset.tokenized
                    ),
                ),
            )

        return self._submit(operation)

    def select(
        self, ds: DatasetRef | Future[DatasetRef], where: str
    ) -> Future[DatasetRef]:
        """Filter with numeric score comparisons; never execute user SQL or Python."""
        predicate = compile_predicate(where)

        def operation() -> DatasetRef:
            dataset = _resolve(ds)
            return cast(
                "DatasetRef",
                self._stage(
                    "select",
                    {"where": where},
                    (dataset.id,),
                    "dataset",
                    lambda path, _id: self._write_documents(
                        path,
                        "select",
                        (
                            (
                                doc,
                                Kept()
                                if predicate(doc)
                                else Dropped(reason=f"filter: {where}"),
                            )
                            for doc in self._service.documents(dataset)
                        ),
                        tokenized=dataset.tokenized,
                    ),
                ),
            )

        return self._submit(operation)

    def decontaminate(
        self,
        ds: DatasetRef | Future[DatasetRef],
        benchmarks: tuple[str, ...],
        ngram: int = 13,
    ) -> Future[DatasetRef]:
        """Drop documents sharing a normalized word n-gram with local UTF-8 benchmark files."""
        if ngram < 1:
            raise ConfigError("ngram must be positive")

        def operation() -> DatasetRef:
            dataset = _resolve(ds)
            paths = tuple(Path(path).resolve() for path in benchmarks)
            snapshots = tuple((str(path), _digest(path)) for path in paths)

            def build(path: Path, _id: str) -> dict[str, object]:
                forbidden: set[str] = set()
                total = 0
                for benchmark in paths:
                    total += benchmark.stat().st_size
                    if total > self._service.reference_max_bytes:
                        raise ConfigError(
                            "benchmark corpus exceeds reference memory budget"
                        )
                    # One record per line; no n-gram may cross benchmark record boundaries.
                    with benchmark.open() as stream:
                        for line in stream:
                            forbidden.update(_word_ngrams(line, ngram))

                def decisions() -> _DecisionStream:
                    for doc in self._service.documents(dataset):
                        contaminated = bool(_word_ngrams(doc.text, ngram) & forbidden)
                        yield (
                            doc,
                            (
                                Dropped(reason=f"benchmark {ngram}-gram overlap")
                                if contaminated
                                else Kept()
                            ),
                        )

                result = self._write_documents(
                    path, "decontaminate", decisions(), tokenized=dataset.tokenized
                )
                if snapshots != tuple((str(p), _digest(p)) for p in paths):
                    raise StageError(
                        "benchmark inputs changed during processing; retry"
                    )
                return result

            return cast(
                "DatasetRef",
                self._stage(
                    "decontaminate",
                    {"benchmarks": snapshots, "ngram": ngram},
                    (dataset.id,),
                    "dataset",
                    build,
                ),
            )

        return self._submit(operation)

    def mix(
        self,
        datasets: tuple[DatasetRef | Future[DatasetRef], ...],
        weights: tuple[float, ...],
        seed: int = 0,
    ) -> Future[DatasetRef]:
        """Deterministically retain each source document with probability weight in [0,1].

        Sources are concatenated in supplied order. This draft recipe does not oversample.
        Repeated document identities are collapsed to their first occurrence.
        """
        if (
            len(datasets) != len(weights)
            or any(not 0 <= w <= 1 for w in weights)
            or seed < 0
        ):
            raise ConfigError(
                "mix needs one finite [0,1] retention weight per dataset and a nonnegative seed"
            )

        def operation() -> DatasetRef:
            refs = tuple(_resolve(ds) for ds in datasets)
            if any(ds.tokenized for ds in refs):
                raise ConfigError("mix text datasets before tokenization")

            def build(path: Path, _id: str) -> dict[str, object]:
                import sqlite3

                with closing(sqlite3.connect(path / "mix.sqlite")) as seen, seen:
                    seen.execute("CREATE TABLE seen (id TEXT PRIMARY KEY)")

                    def decisions() -> _DecisionStream:
                        for dataset, weight in zip(refs, weights, strict=True):
                            for doc in self._service.documents(dataset):
                                inserted = seen.execute(
                                    "INSERT OR IGNORE INTO seen VALUES (?)", (doc.id,)
                                ).rowcount
                                uniform = (
                                    int.from_bytes(
                                        sha256(
                                            f"{seed}:{dataset.id}:{doc.id}".encode()
                                        ).digest(),
                                        "big",
                                    )
                                    / 2**256
                                )
                                keep = inserted == 1 and (
                                    weight == 1 or uniform < weight
                                )
                                metadata = frozendict(
                                    dict(
                                        doc.metadata,
                                        mix_dataset=dataset.id,
                                        mix_weight=str(weight),
                                        mix_seed=str(seed),
                                    )
                                )
                                yield (
                                    attrs.evolve(doc, metadata=metadata),
                                    (
                                        Kept(reason="mix selected")
                                        if keep
                                        else Dropped(
                                            reason="mix not selected or repeated identity"
                                        )
                                    ),
                                )

                    result = self._write_documents(path, "mix", decisions())
                (path / "mix.sqlite").unlink()
                return result

            return cast(
                "DatasetRef",
                self._stage(
                    "mix",
                    {"weights": weights, "seed": seed},
                    tuple(ds.id for ds in refs),
                    "dataset",
                    build,
                ),
            )

        return self._submit(operation)

    def train_tokenizer(
        self, ds: DatasetRef | Future[DatasetRef], params: BPEParams
    ) -> Future[TokenizerRef]:
        """Train deterministic byte BPE; empty datasets retain the base vocabulary."""

        def operation() -> TokenizerRef:
            dataset = _resolve(ds)

            def build(path: Path, _id: str) -> dict[str, object]:
                texts = (doc.text for doc in self._service.documents(dataset))
                model = (
                    self._service._native.train(texts, params)
                    if self._service._native is not None
                    else bpe.train(texts, params)
                )
                (path / "tokenizer.json").write_text(canonical(model))
                return {"count": 258 + len(model.merges), "stats": {}}

            return cast(
                "TokenizerRef",
                self._stage(
                    "train_tokenizer", params, (dataset.id,), "tokenizer", build
                ),
            )

        return self._submit(operation)

    def tokenize(
        self,
        ds: DatasetRef | Future[DatasetRef],
        tok: TokenizerRef | Future[TokenizerRef],
    ) -> Future[DatasetRef]:
        """Attach token IDs and UTF-8 byte offsets without changing source identities."""

        def operation() -> DatasetRef:
            dataset, tokenizer = _resolve(ds), _resolve(tok)

            def build(path: Path, _id: str) -> dict[str, object]:
                model = self._service.tokenizer(tokenizer)

                def decisions() -> _DecisionStream:
                    for doc in self._service.documents(dataset):
                        tokens = (
                            self._service._native.encode(model, doc.text)
                            if self._service._native is not None
                            else model.encode(doc.text)
                        )
                        yield (
                            attrs.evolve(
                                doc, tokens=tokens, byte_offsets=model.offsets(tokens)
                            ),
                            Kept(reason="tokenized"),
                        )

                return self._write_documents(
                    path, "tokenize", decisions(), tokenized=True
                )

            return cast(
                "DatasetRef",
                self._stage(
                    "tokenize", {}, (dataset.id, tokenizer.id), "dataset", build
                ),
            )

        return self._submit(operation)

    def pack(
        self,
        ds: DatasetRef | Future[DatasetRef],
        tok: TokenizerRef | Future[TokenizerRef],
        params: PackParams,
    ) -> Future[ShardsRef]:
        """Tokenize then pack; long documents span sequences without lost provenance."""
        tokenized = self.tokenize(ds, tok)

        def operation() -> ShardsRef:
            dataset, tokenizer = tokenized.result(), _resolve(tok)

            def build(path: Path, identifier: str) -> dict[str, object]:
                documents = self._service.documents(dataset)
                packer = (
                    self._service._native.pack(documents, params, identifier)
                    if self._service._native is not None
                    else reference_pack(documents, params, identifier)
                )
                tokens = count = 0
                with (
                    _Rows(path / "rows.parquet") as output,
                    _Rows(path / "segments.parquet") as segments,
                ):
                    for sequence in packer:
                        output.write(sequence.id, sequence)
                        count += 1
                        tokens += sequence.valid_tokens
                        for segment in sequence.segments:
                            segments.write(
                                segment.doc_id,
                                {"sequence_id": sequence.id, "segment": segment},
                            )
                input_manifest = self._service._store.manifest(dataset.id, verify=False)
                input_stats = cast("dict[str, int]", input_manifest["stats"])
                available = input_stats["tokens"] + (
                    dataset.count if params.add_eos else 0
                )
                return {
                    "count": count,
                    "sequence_length": params.sequence_length,
                    "padding_tokens": count * params.sequence_length - tokens,
                    "discarded_tail_tokens": available - tokens,
                    "stats": {"tokens": tokens, "sequences": count},
                }

            return cast(
                "ShardsRef",
                self._stage(
                    "pack", params, (dataset.id, tokenizer.id), "shards", build
                ),
            )

        return self._submit(operation)


class ServiceClient:
    """Own local storage and execution; native mode is the default, never a silent fallback."""

    def __init__(
        self,
        root: str | Path = ".galactus",
        *,
        backend: Literal["rust", "reference"] = "rust",
        reference_max_bytes: int = 16_000_000,
    ) -> None:
        if backend not in ("rust", "reference") or reference_max_bytes < 1:
            raise ConfigError(
                "choose rust or reference and a positive reference_max_bytes"
            )
        self._native = None
        if backend == "rust":
            self._native = _load_native()
        self.backend = backend
        self.reference_max_bytes = reference_max_bytes
        self._store = _Store(Path(root))
        self._executor = LocalExecutor()
        self._closed = False

    def _emit(self, event: Event) -> None:
        self._store.record_event(event.run_id, canonical(event))

    def events(self, after: int = 0) -> EventStream:
        """Create an independent durable event cursor; zero replays the full log.

        Examples:
            On an empty store, service.events().recv_timeout(0) returns None.
        """
        return EventStream(_RecordedBus(self._store, after))

    @contextmanager
    def run(
        self, name: str = "pipeline", config: frozendict[str, str] = frozendict()
    ) -> Generator[DataClient]:
        """Create a run, await all submitted work, and durably mark its final state.

        Examples:
            An empty run succeeds with no stage records.
        """
        if self._closed:
            raise ConfigError("service is closed; construct a new ServiceClient")
        run_id = RunId(uuid.uuid4().hex)
        self._store.execute(
            "INSERT INTO runs VALUES (?,?,?,?,?,?,?)",
            [run_id, name, "running", canonical(config), time.time(), None, None],
        )
        client = DataClient(self, run_id)
        error: BaseException | None = None
        try:
            yield client
        except BaseException as failure:  # noqa: BLE001 — persist run state, then re-raise below.
            error = failure
        finally:
            client._closed = True
            for future in client._futures:
                try:
                    future.result()
                except Exception as failure:  # noqa: BLE001 — collect worker failures and re-raise below.
                    if error is None:
                        error = failure
            status = "failed" if error is not None else "completed"
            self._store.execute(
                "UPDATE runs SET status=?,finished=?,error=? WHERE id=?",
                [status, time.time(), str(error) if error else None, run_id],
            )
        if error is not None:
            raise error

    def documents(self, dataset: DatasetRef) -> Iterator[Document]:
        """Stream dataset records; an empty dataset yields no records."""
        manifest = self._store.manifest(dataset.id)
        if manifest["kind"] != "dataset":
            raise ConfigError("expected a dataset artifact")
        converter = _converter()
        for row in self._store.rows(dataset.id):
            yield converter.structure(row, Document)

    def tokenizer(self, reference: TokenizerRef) -> bpe.ByteBPE:
        """Load a tokenizer, including a zero-merge base vocabulary."""
        manifest = self._store.manifest(reference.id)
        if manifest["kind"] != "tokenizer":
            raise ConfigError("expected a tokenizer artifact")
        raw = json.loads(
            (self._store.path(reference.id) / "tokenizer.json").read_text()
        )
        return bpe.ByteBPE(merges=tuple(tuple(pair) for pair in raw["merges"]))

    def close(self) -> None:
        """Release workers and storage; repeated close is harmless."""
        if not self._closed:
            self._executor.close()
            self._store.close()
            self._closed = True
            logging.getLogger(__name__).info("closed Galactus service")

    def __enter__(self) -> Self:
        return self

    def __exit__(self, *_: object) -> None:
        self.close()
