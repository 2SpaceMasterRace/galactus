"""Immutable values shared by the SDK, execution engine and lineage queries."""

from collections.abc import Iterator
from math import isfinite
from typing import Literal, NewType

import attrs

from galactus.errors import ConfigError

__all__ = [
    "ArtifactId",
    "BPEParams",
    "DatasetId",
    "DatasetRef",
    "DocId",
    "Document",
    "Dropped",
    "Event",
    "Kept",
    "MinHashParams",
    "PackParams",
    "PackedSeq",
    "Progress",
    "RunFailed",
    "RunId",
    "Sample",
    "Segment",
    "SeqId",
    "ShardsRef",
    "Source",
    "StageFinished",
    "StageStarted",
    "StageStats",
    "TokenizerRef",
]

DatasetId = NewType("DatasetId", str)
ArtifactId = NewType("ArtifactId", str)
DocId = NewType("DocId", str)
SeqId = NewType("SeqId", str)
RunId = NewType("RunId", str)


def _positive(_: object, attribute: attrs.Attribute[int], value: int) -> None:
    if not isinstance(value, int) or isinstance(value, bool) or value < 1:
        raise ConfigError(f"{attribute.name} must be a positive integer")


def _nonnegative(_: object, attribute: attrs.Attribute[int], value: int) -> None:
    if not isinstance(value, int) or isinstance(value, bool) or value < 0:
        raise ConfigError(f"{attribute.name} must be nonnegative")


@attrs.frozen(slots=True, kw_only=True)
class Source:
    """A local UTF-8 input; JSONL records contain text, optional id and url."""

    # Invariant: explicit format and a bounded record size.
    path: str
    format: Literal["jsonl", "text", "html"] = "jsonl"
    max_document_bytes: int = attrs.field(default=8_000_000, validator=_positive)

    def __attrs_post_init__(self) -> None:
        if not self.path or self.format not in ("jsonl", "text", "html"):
            raise ConfigError("source requires a path and format jsonl, text or html")


@attrs.frozen(slots=True, kw_only=True)
class Document:
    """Text plus provenance; byte offsets are half-open UTF-8 ranges per token."""

    # Invariant: immutable metadata; tokens and offsets have equal lengths.
    id: DocId
    text: str
    source: str
    source_offset: int = attrs.field(default=0, validator=_nonnegative)
    url: str | None = None
    original_id: str | None = None
    scores: frozendict[str, float] = attrs.field(factory=frozendict)
    metadata: frozendict[str, str] = attrs.field(factory=frozendict)
    tokens: tuple[int, ...] = ()
    byte_offsets: tuple[tuple[int, int], ...] = ()

    def __attrs_post_init__(self) -> None:
        if not self.id or len(self.tokens) != len(self.byte_offsets):
            raise ConfigError("document needs an ID and matching token/offset lengths")
        if not isinstance(self.scores, frozendict) or not isinstance(
            self.metadata, frozendict
        ):
            raise ConfigError("document scores and metadata must be frozendict values")
        if not all(isfinite(v) for v in self.scores.values()):
            raise ConfigError("document scores must be finite")
        if not isinstance(self.tokens, tuple) or not isinstance(
            self.byte_offsets, tuple
        ):
            raise ConfigError("document token collections must be tuples")
        cursor = 0
        for token, span in zip(self.tokens, self.byte_offsets, strict=True):
            if (
                not isinstance(span, tuple)
                or len(span) != 2
                or span[0] != cursor
                or span[1] <= cursor
                or token < 0
            ):
                raise ConfigError(
                    "token offsets must be contiguous positive byte spans"
                )
            cursor = span[1]


@attrs.frozen(slots=True, kw_only=True)
class DatasetRef:
    """Content-addressed dataset; location is resolved by the owning service."""

    # Invariant: counts cannot be negative.
    id: DatasetId
    count: int = attrs.field(validator=_nonnegative)
    tokenized: bool = False

    def __len__(self) -> int:
        return self.count


@attrs.frozen(slots=True, kw_only=True)
class TokenizerRef:
    """Reference to a deterministic byte-level BPE vocabulary."""

    # Invariant: all 256 bytes and two special tokens are represented.
    id: ArtifactId
    vocab_size: int

    def __attrs_post_init__(self) -> None:
        if self.vocab_size < 258:
            raise ConfigError("tokenizer vocabulary must contain at least 258 tokens")


@attrs.frozen(slots=True, kw_only=True)
class ShardsRef:
    """Packed output and its counts; sequence IDs are stable within the artifact."""

    # Invariant: nonnegative count and positive sequence length.
    id: ArtifactId
    count: int = attrs.field(validator=_nonnegative)
    sequence_length: int = attrs.field(validator=_positive)

    def __len__(self) -> int:
        return self.count

    def __iter__(self) -> Iterator[SeqId]:
        return (SeqId(f"{self.id}:{i}") for i in range(self.count))


@attrs.frozen(slots=True, kw_only=True)
class MinHashParams:
    """Seeded 64-bit MinHash with LSH candidates and exact Jaccard verification."""

    # Invariant: signature size = bands * rows; threshold in (0, 1].
    shingle_size: int = attrs.field(default=5, validator=_positive)
    bands: int = attrs.field(default=16, validator=_positive)
    rows: int = attrs.field(default=4, validator=_positive)
    threshold: float = 0.8
    seed: int = attrs.field(default=0, validator=_nonnegative)

    def __attrs_post_init__(self) -> None:
        if not 0 < self.threshold <= 1:
            raise ConfigError("MinHash threshold must be in (0, 1]")


@attrs.frozen(slots=True, kw_only=True)
class BPEParams:
    """Byte BPE training limits; the deterministic prefix sample bounds memory."""

    # Invariant: base bytes/specials always fit; sampling is explicit in the cache key.
    vocab_size: int = 300
    min_frequency: int = attrs.field(default=2, validator=_positive)
    max_train_bytes: int = attrs.field(default=1_000_000, validator=_positive)

    def __attrs_post_init__(self) -> None:
        if self.vocab_size < 258:
            raise ConfigError("vocab_size must be at least 258")


@attrs.frozen(slots=True, kw_only=True)
class PackParams:
    """Fixed-length packing; PAD=256 and EOS=257 never collide with byte tokens."""

    # Invariant: positive size; padding is distinguished by the attention mask.
    sequence_length: int = attrs.field(default=2048, validator=_positive)
    add_eos: bool = True
    drop_remainder: bool = False


@attrs.frozen(slots=True, kw_only=True)
class Segment:
    """One document's contiguous tokens in a packed sequence, including its EOS."""

    # Invariant: token ranges have the same positive length.
    doc_id: DocId
    start: int
    end: int
    doc_token_start: int
    doc_token_end: int

    def __attrs_post_init__(self) -> None:
        if (
            self.start < 0
            or self.doc_token_start < 0
            or self.end <= self.start
            or self.end - self.start != self.doc_token_end - self.doc_token_start
        ):
            raise ConfigError("segment must have matching positive half-open ranges")


@attrs.frozen(slots=True, kw_only=True)
class PackedSeq:
    """One fixed-length sequence; segments cover exactly the non-padding prefix."""

    # Invariant: contiguous segments cover all valid tokens without overlap.
    id: SeqId
    tokens: tuple[int, ...]
    valid_tokens: int
    segments: tuple[Segment, ...]

    def __attrs_post_init__(self) -> None:
        cursor = 0
        for segment in self.segments:
            if segment.start != cursor:
                raise ConfigError("packed segments contain a gap or overlap")
            cursor = segment.end
        if cursor != self.valid_tokens or not 0 <= cursor <= len(self.tokens):
            raise ConfigError("segments must cover every non-padding token")
        if any(t != 256 for t in self.tokens[cursor:]):
            raise ConfigError("padding must use token 256")


@attrs.frozen(slots=True, kw_only=True)
class Kept:
    """An accepted document with a stable explanation and optional cluster."""

    # Invariant: tagged immutable decision.
    reason: str = "accepted"
    cluster: str | None = None
    tag: Literal["kept"] = attrs.field(default="kept", init=False)


@attrs.frozen(slots=True, kw_only=True)
class Dropped:
    """A rejected document; rejection is an expected value."""

    # Invariant: tagged immutable decision.
    reason: str
    cluster: str | None = None
    tag: Literal["dropped"] = attrs.field(default="dropped", init=False)


@attrs.frozen(slots=True, kw_only=True)
class StageStats:
    """Observed counts and durations, never estimated or fabricated telemetry."""

    # Invariant: processed = kept + dropped for document stages.
    processed: int = attrs.field(default=0, validator=_nonnegative)
    kept: int = attrs.field(default=0, validator=_nonnegative)
    dropped: int = attrs.field(default=0, validator=_nonnegative)
    tokens: int = attrs.field(default=0, validator=_nonnegative)
    sequences: int = attrs.field(default=0, validator=_nonnegative)
    elapsed_seconds: float = 0.0
    cache_hit: bool = False
    rss_bytes: int | None = None
    cpu_seconds: float | None = None

    def __attrs_post_init__(self) -> None:
        if self.processed != self.kept + self.dropped or self.elapsed_seconds < 0:
            raise ConfigError("stage counts or duration are inconsistent")


@attrs.frozen(slots=True, kw_only=True)
class StageStarted:
    """A stage began, including a cache lookup."""

    # Invariant: run and artifact identity accompany each event.
    run_id: RunId
    stage: str
    artifact_id: str
    tag: Literal["StageStarted"] = attrs.field(default="StageStarted", init=False)


@attrs.frozen(slots=True, kw_only=True)
class Progress:
    """Actual progress snapshot after persisted output batches."""

    # Invariant: metrics carry the same run and stage identity.
    run_id: RunId
    stage: str
    stats: StageStats
    tag: Literal["Progress"] = attrs.field(default="Progress", init=False)


@attrs.frozen(slots=True, kw_only=True)
class Sample:
    """A bounded, real document sample and its decision."""

    # Invariant: no synthetic content.
    run_id: RunId
    stage: str
    doc_id: DocId
    text: str
    decision: Kept | Dropped
    tag: Literal["Sample"] = attrs.field(default="Sample", init=False)


@attrs.frozen(slots=True, kw_only=True)
class StageFinished:
    """A committed artifact is available."""

    # Invariant: finished implies artifact and lineage files were committed.
    run_id: RunId
    stage: str
    artifact_id: str
    stats: StageStats
    tag: Literal["StageFinished"] = attrs.field(default="StageFinished", init=False)


@attrs.frozen(slots=True, kw_only=True)
class RunFailed:
    """An actionable operational error associated with a run."""

    # Invariant: failure is explicit and carries contextual text.
    run_id: RunId
    stage: str
    message: str
    tag: Literal["RunFailed"] = attrs.field(default="RunFailed", init=False)


type Event = StageStarted | Progress | Sample | StageFinished | RunFailed
