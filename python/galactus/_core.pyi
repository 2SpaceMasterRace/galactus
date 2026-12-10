"""PROPOSED Rust ABI v1, pending teammate review; no native implementation is supplied."""

from collections.abc import Iterable, Iterator

from galactus._reference.bpe import ByteBPE
from galactus.types import (
    BPEParams,
    Document,
    Dropped,
    Kept,
    MinHashParams,
    PackedSeq,
    PackParams,
)

ABI_VERSION: str

def exact(
    documents: Iterable[Document],
) -> Iterator[tuple[Document, Kept | Dropped]]: ...
def deduplicate(
    documents: Iterable[Document], params: MinHashParams
) -> Iterator[tuple[Document, Kept | Dropped]]: ...
def train(texts: Iterable[str], params: BPEParams) -> ByteBPE: ...
def encode(model: ByteBPE, text: str) -> tuple[int, ...]: ...
def pack(
    documents: Iterable[Document], params: PackParams, artifact_id: str
) -> Iterator[PackedSeq]: ...
