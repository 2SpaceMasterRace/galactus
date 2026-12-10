"""Load and validate the optional native extension at the backend boundary."""

from collections.abc import Iterable, Iterator
from typing import Protocol, cast

from galactus._reference.bpe import ByteBPE
from galactus.errors import IntegrationUnavailable
from galactus.types import (
    BPEParams,
    Document,
    Dropped,
    Kept,
    MinHashParams,
    PackedSeq,
    PackParams,
)

__all__: list[str] = []


class _Native(Protocol):
    def exact(
        self, documents: Iterable[Document]
    ) -> Iterator[tuple[Document, Kept | Dropped]]: ...
    def deduplicate(
        self, documents: Iterable[Document], params: MinHashParams
    ) -> Iterator[tuple[Document, Kept | Dropped]]: ...
    def train(self, texts: Iterable[str], params: BPEParams) -> ByteBPE: ...
    def encode(self, model: ByteBPE, text: str) -> tuple[int, ...]: ...
    def pack(
        self, documents: Iterable[Document], params: PackParams, artifact_id: str
    ) -> Iterator[PackedSeq]: ...


def _load_native() -> _Native:
    try:
        from galactus import _core
    except ImportError as error:
        raise IntegrationUnavailable(
            "galactus._core is unavailable; build the teammate-owned Rust package or explicitly select backend='reference'"
        ) from error
    missing = tuple(
        name
        for name in ("exact", "deduplicate", "train", "encode", "pack")
        if not callable(getattr(_core, name, None))
    )
    if missing:
        raise IntegrationUnavailable(
            f"Rust bindings missing {', '.join(missing)}; reconcile _core.pyi before selecting native mode"
        )
    if getattr(_core, "ABI_VERSION", None) != "1":
        raise IntegrationUnavailable(
            "Rust ABI is incompatible; reconcile docs/rfcs/0001-contracts.md"
        )
    return cast("_Native", _core)
