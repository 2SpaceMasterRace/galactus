"""Exact and MinHash/LSH reference algorithms, with deterministic components."""

import re
from collections import defaultdict
from collections.abc import Iterable, Iterator
from hashlib import sha256

from galactus.types import Document, Dropped, Kept, MinHashParams

__all__ = ["deduplicate", "exact", "jaccard", "shingles", "signature"]


def shingles(text: str, size: int) -> frozenset[str]:
    """Return casefolded Unicode word shingles; short text is one shingle.

    Examples:
        >>> shingles('', 5)
        frozenset()
    """
    words = re.findall(r"\w+", text.casefold())
    if not words:
        return frozenset()
    return frozenset(
        "\x1f".join(words[i : i + size]) for i in range(max(1, len(words) - size + 1))
    )


def jaccard(left: frozenset[str], right: frozenset[str]) -> float:
    """Calculate set Jaccard; two empty sets have similarity one.

    Examples:
        >>> jaccard(frozenset(), frozenset())
        1.0
    """
    union = left | right
    return len(left & right) / len(union) if union else 1.0


def signature(values: frozenset[str], params: MinHashParams) -> tuple[int, ...]:
    """Compute independent SHA-256-derived unsigned 64-bit minima.

    Examples:
        >>> len(signature(frozenset(), MinHashParams(bands=1, rows=2)))
        2
    """
    maximum = (1 << 64) - 1
    return tuple(
        min(
            (
                int.from_bytes(
                    sha256(f"{params.seed}:{i}:".encode() + word.encode()).digest()[:8],
                    "big",
                )
                for word in values
            ),
            default=maximum,
        )
        for i in range(params.bands * params.rows)
    )


def exact(documents: Iterable[Document]) -> Iterator[tuple[Document, Kept | Dropped]]:
    """Keep the first byte-identical UTF-8 document; preserve input order.

    Examples:
        >>> list(exact(()))
        []
    """
    seen: dict[str, str] = {}
    for document in documents:
        digest = sha256(document.text.encode()).hexdigest()
        previous = seen.get(digest)
        if previous is None:
            seen[digest] = str(document.id)
            yield document, Kept(cluster=str(document.id))
        else:
            yield document, Dropped(reason="exact duplicate", cluster=previous)


def deduplicate(
    documents: Iterable[Document], params: MinHashParams
) -> Iterator[tuple[Document, Kept | Dropped]]:
    """Find verified LSH edges, then keep first member of each connected component.

    LSH can miss similar pairs. Clusters are transitive connected components,
    not a promise that every member exceeds threshold against the representative.
    This oracle retains all shingles; callers enforce a reference corpus budget.

    Examples:
        >>> list(deduplicate((), MinHashParams()))
        []
    """
    docs: list[Document] = []
    sets: list[frozenset[str]] = []
    parents: list[int] = []
    buckets: dict[tuple[int, tuple[int, ...]], list[int]] = defaultdict(list)
    exact_seen: dict[str, int] = {}

    def root(index: int) -> int:
        while parents[index] != index:
            parents[index] = parents[parents[index]]
            index = int(parents[index])
        return index

    for doc in documents:
        i = len(docs)
        docs.append(doc)
        values = shingles(doc.text, params.shingle_size)
        sets.append(values)
        parents.append(i)
        sig = signature(values, params)
        digest = sha256(doc.text.encode()).hexdigest()
        candidates: set[int] = set()
        if digest in exact_seen:
            candidates.add(exact_seen[digest])
        exact_seen[digest] = i
        for band in range(params.bands):
            key = (band, sig[band * params.rows : (band + 1) * params.rows])
            candidates.update(buckets[key])
            buckets[key].append(i)
        for other in sorted(candidates):
            if (
                doc.text == docs[other].text
                or jaccard(values, sets[other]) >= params.threshold
            ):
                a, b = root(i), root(other)
                parents[max(a, b)] = min(a, b)
    for i, doc in enumerate(docs):
        representative = root(i)
        cluster = str(docs[representative].id)
        yield (
            doc,
            (
                Kept(cluster=cluster)
                if representative == i
                else Dropped(reason="MinHash component duplicate", cluster=cluster)
            ),
        )
