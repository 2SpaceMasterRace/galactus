"""Byte BPE with deterministic pair ties and lossless Unicode round trips."""

from collections import Counter
from collections.abc import Iterable
from itertools import pairwise

import attrs

from galactus.errors import ConfigError
from galactus.types import BPEParams

__all__ = ["ByteBPE", "train"]


def _merge(
    tokens: tuple[int, ...], pair: tuple[int, int], replacement: int
) -> tuple[int, ...]:
    output: list[int] = []
    index = 0
    while index < len(tokens):
        if index + 1 < len(tokens) and (tokens[index], tokens[index + 1]) == pair:
            output.append(replacement)
            index += 2
        else:
            output.append(tokens[index])
            index += 1
    return tuple(output)


@attrs.frozen(slots=True, kw_only=True)
class ByteBPE:
    """Ordered merge rules; byte tokens 0..255, PAD 256, EOS 257."""

    # Invariant: a merge may refer only to tokens defined earlier.
    merges: tuple[tuple[int, int], ...] = ()

    def __attrs_post_init__(self) -> None:
        for i, pair in enumerate(self.merges):
            if len(pair) != 2 or any(
                t < 0 or t in (256, 257) or t >= 258 + i for t in pair
            ):
                raise ConfigError("BPE merge references an undefined or special token")

    def encode(self, text: str) -> tuple[int, ...]:
        """Encode complete UTF-8 bytes without normalization or unknown tokens.

        Examples:
            >>> ByteBPE().encode('')
            ()
        """
        tokens = tuple(text.encode("utf-8"))
        for i, pair in enumerate(self.merges):
            tokens = _merge(tokens, pair, 258 + i)
        return tokens

    def vocabulary(self) -> tuple[bytes, ...]:
        """Return token byte strings; specials decode to empty bytes.

        Examples:
            >>> len(ByteBPE().vocabulary())
            258
        """
        values = [bytes([i]) for i in range(256)] + [b"", b""]
        for left, right in self.merges:
            values.append(values[left] + values[right])
        return tuple(values)

    def decode(self, tokens: tuple[int, ...]) -> str:
        """Decode a complete document; a partial byte sequence may be invalid UTF-8.

        Examples:
            >>> ByteBPE().decode(())
            ''
        """
        vocabulary = self.vocabulary()
        if any(token < 0 or token >= len(vocabulary) for token in tokens):
            raise ConfigError("token ID is outside this vocabulary")
        return b"".join(vocabulary[token] for token in tokens).decode("utf-8")

    def offsets(self, tokens: tuple[int, ...]) -> tuple[tuple[int, int], ...]:
        """Map each token to a half-open UTF-8 byte range.

        Examples:
            >>> ByteBPE().offsets(())
            ()
        """
        vocabulary = self.vocabulary()
        cursor = 0
        result = []
        for token in tokens:
            end = cursor + len(vocabulary[token])
            result.append((cursor, end))
            cursor = end
        return tuple(result)


def train(texts: Iterable[str], params: BPEParams) -> ByteBPE:
    """Train on a bounded prefix, never counting pairs across document boundaries.

    Ties are resolved by ascending token pair. Training may stop below the requested
    vocabulary size when no pair reaches min_frequency.

    Examples:
        >>> train((), BPEParams()).merges
        ()
    """
    corpus: list[tuple[int, ...]] = []
    remaining = params.max_train_bytes
    for text in texts:
        encoded = text.encode()[:remaining]
        corpus.append(tuple(encoded))
        remaining -= len(encoded)
        if remaining == 0:
            break
    merges: list[tuple[int, int]] = []
    for token_id in range(258, params.vocab_size):
        counts: Counter[tuple[int, int]] = Counter()
        for tokens in corpus:
            counts.update(pairwise(tokens))
        if not counts:
            break
        pair = min(counts, key=lambda p: (-counts[p], p))
        if counts[pair] < params.min_frequency:
            break
        merges.append(pair)
        corpus = [_merge(tokens, pair, token_id) for tokens in corpus]
    return ByteBPE(merges=tuple(merges))
