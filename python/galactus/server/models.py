"""Draft v0 HTTP boundary types; generated schemas are the frontend handoff."""

from typing import Annotated, Literal

from pydantic import BaseModel, ConfigDict, Field, JsonValue, TypeAdapter

__all__ = [
    "ArtifactModel",
    "ErrorModel",
    "EventEnvelope",
    "EventModel",
    "MetricModel",
    "MosaicRequest",
    "PageModel",
    "RunModel",
    "StageModel",
    "StatsModel",
    "TableRequest",
    "TablesModel",
]


class _Boundary(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)


class ErrorModel(_Boundary):
    """Consistent, actionable API failure."""

    code: str
    message: str


class StatsModel(_Boundary):
    """Observed stage metrics; elapsed_seconds excludes queue time."""

    processed: int = Field(ge=0)
    kept: int = Field(ge=0)
    dropped: int = Field(ge=0)
    tokens: int = Field(ge=0)
    sequences: int = Field(ge=0)
    elapsed_seconds: float = Field(ge=0)
    cache_hit: bool
    rss_bytes: int | None = Field(default=None, ge=0)
    cpu_seconds: float | None = Field(default=None, ge=0)


class _Started(_Boundary):
    tag: Literal["StageStarted"]
    run_id: str
    stage: str
    artifact_id: str


class _Progress(_Boundary):
    tag: Literal["Progress"]
    run_id: str
    stage: str
    stats: StatsModel


class _Decision(_Boundary):
    tag: Literal["kept", "dropped"]
    reason: str
    cluster: str | None


class _Sample(_Boundary):
    tag: Literal["Sample"]
    run_id: str
    stage: str
    doc_id: str
    text: str
    decision: _Decision


class _Finished(_Boundary):
    tag: Literal["StageFinished"]
    run_id: str
    stage: str
    artifact_id: str
    stats: StatsModel


class _Failed(_Boundary):
    tag: Literal["RunFailed"]
    run_id: str
    stage: str
    message: str


type EventModel = Annotated[
    _Started | _Progress | _Sample | _Finished | _Failed, Field(discriminator="tag")
]


class EventEnvelope(_Boundary):
    """Global monotonic sequence cursor and a typed event."""

    seq: int = Field(ge=1)
    created: float
    event: EventModel


class RunModel(_Boundary):
    """Run configuration and persisted lifecycle state."""

    id: str
    name: str
    status: Literal["running", "completed", "failed", "interrupted"]
    config: dict[str, str]
    started: float
    finished: float | None
    error: str | None


class StageModel(_Boundary):
    """One operation execution within a run, including cache reuse."""

    run_id: str
    artifact_id: str
    operation: str
    stats: StatsModel
    ordinal: int


class ArtifactModel(_Boundary):
    """Artifact metadata; parameters vary by operation and are JSON values."""

    id: str
    operation: str
    version: str
    parameters: JsonValue
    inputs: list[str]
    kind: Literal["dataset", "tokenizer", "shards"]
    backend: Literal["reference", "rust"]
    count: int
    stats: dict[str, int]
    checksums: dict[str, str]
    tokenized: bool | None = None
    sequence_length: int | None = None
    padding_tokens: int | None = None
    discarded_tail_tokens: int | None = None


class PageModel(_Boundary):
    """Bounded generic analytical page; event messages remain fully discriminated."""

    items: list[JsonValue]
    offset: int
    next_offset: int | None


class TableRequest(_Boundary):
    """Safe draft WebSocket paging request; this is not the Perspective protocol."""

    artifact_id: str = Field(pattern=r"^[a-f0-9]{64}$")
    table: Literal["documents", "decisions", "segments"] = "documents"
    row_id: str | None = None
    limit: int = Field(default=100, ge=1, le=500)
    offset: int = Field(default=0, ge=0)


class MosaicRequest(_Boundary):
    """Mosaic HTTP query envelope restricted to read-only analytical results."""

    type: Literal["json", "arrow"]
    sql: str = Field(min_length=1, max_length=16_384)


class TablesModel(_Boundary):
    """Artifact-scoped table names and compatible transport endpoints."""

    tables: list[str]
    perspective_url: str
    mosaic_url: str
    perspective_version: str = "5.12.0"


class MetricModel(_Boundary):
    """Measured process-wide CPU and peak RSS, sampled while a stage executes."""

    run_id: str
    stage: str
    created: float
    cpu_seconds: float = Field(ge=0)
    peak_rss_bytes: int = Field(ge=0)
    cpu_percent: float | None = Field(ge=0)


def _json_value(value: object) -> JsonValue:
    return TypeAdapter(JsonValue).validate_python(value)


def _json_list(value: object) -> list[JsonValue]:
    return TypeAdapter(list[JsonValue]).validate_python(value)


def _json_text(value: str) -> JsonValue:
    return TypeAdapter(JsonValue).validate_json(value)
