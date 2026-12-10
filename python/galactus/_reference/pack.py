"""Streaming fixed-length packing with exact token provenance."""

from collections.abc import Iterable, Iterator

from galactus.types import Document, PackedSeq, PackParams, Segment, SeqId

__all__ = ["pack"]


def pack(
    documents: Iterable[Document], params: PackParams, artifact_id: str
) -> Iterator[PackedSeq]:
    """Split long documents and pad only the final incomplete sequence.

    EOS belongs to the originating document at token offset len(document.tokens).
    Empty documents contribute EOS when enabled. drop_remainder discards only the
    last partial sequence; the caller records the discarded token count.

    Examples:
        >>> list(pack((), PackParams(sequence_length=2), 'empty'))
        []
    """
    tokens: list[int] = []
    segments: list[Segment] = []
    index = 0
    for document in documents:
        values = document.tokens + ((257,) if params.add_eos else ())
        offset = 0
        while offset < len(values):
            take = min(params.sequence_length - len(tokens), len(values) - offset)
            start = len(tokens)
            tokens.extend(values[offset : offset + take])
            segments.append(
                Segment(
                    doc_id=document.id,
                    start=start,
                    end=start + take,
                    doc_token_start=offset,
                    doc_token_end=offset + take,
                )
            )
            offset += take
            if len(tokens) == params.sequence_length:
                yield PackedSeq(
                    id=SeqId(f"{artifact_id}:{index}"),
                    tokens=tuple(tokens),
                    valid_tokens=len(tokens),
                    segments=tuple(segments),
                )
                index += 1
                tokens = []
                segments = []
    if tokens and not params.drop_remainder:
        valid = len(tokens)
        tokens.extend([256] * (params.sequence_length - valid))
        yield PackedSeq(
            id=SeqId(f"{artifact_id}:{index}"),
            tokens=tuple(tokens),
            valid_tokens=valid,
            segments=tuple(segments),
        )
