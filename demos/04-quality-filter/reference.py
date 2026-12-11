"""Pinned DataTrove decisions and independently calculated audit scores."""

import re
from collections import Counter
from functools import cache
from math import inf, nextafter

import regex
from datatrove.data import Document
from datatrove.pipeline.filters import (
    FineWebQualityFilter,
    GopherQualityFilter,
    GopherRepetitionFilter,
)
from datatrove.pipeline.filters.gopher_repetition_filter import find_all_duplicate
from datatrove.utils.text import PUNCTUATION_SET
from datatrove.utils.word_tokenizers import WordTokenizer
from unicodedata2 import category


class _UnicodeCharacter(str):
    def isalpha(self):
        return category(self).startswith("L")


class _UnicodeToken(str):
    def __iter__(self):
        return map(_UnicodeCharacter, str(self))


@cache
def _different_letters():
    # DataTrove iterates token characters and calls the host's isalpha().
    # Bridge just the code points where host Python and Unicode 18 disagree.
    return frozenset(
        c
        for c in map(chr, range(0x110000))
        if c.isalpha() != category(c).startswith("L")
    )


class NativeWords(WordTokenizer):
    """Express Galactus's segmentation independently using Unicode 18 categories."""

    pattern = regex.compile(r"[\p{L}\p{M}\p{N}]+|[^\s\x1c-\x1f]")

    def word_tokenize(self, text):
        """Return Unicode word runs and standalone non-whitespace symbols."""
        tokens = self.pattern.findall(text)
        differing = _different_letters()
        return [
            _UnicodeToken(token) if not differing.isdisjoint(token) else token
            for token in tokens
        ]

    def sent_tokenize(self, text):
        """Reject sentence tokenization, which the R4 oracle never requests."""
        raise NotImplementedError("R4 does not score sentences")

    def span_tokenize(self, text):
        """Reject sentence spans, which the R4 oracle never requests."""
        raise NotImplementedError("R4 does not score sentence spans")


REASONS = {
    "gopher_short_doc": "min-words",
    "gopher_long_doc": "max-words",
    "gopher_below_avg_threshold": "min-word-length",
    "gopher_above_avg_threshold": "max-word-length",
    "gopher_too_many_hashes": "hash-frac",
    "gopher_too_many_ellipsis": "ellipsis-frac",
    "gopher_too_many_bullets": "bullet-line-frac",
    "gopher_too_many_end_ellipsis": "ellipsis-line-frac",
    "gopher_below_alpha_threshold": "alpha-word-frac",
    "gopher_enough_stop_words": "min-stop-words",
    "dup_para_frac": "dup-para-frac",
    "dup_para_char_frac": "dup-para-char-frac",
    "dup_line_frac": "dup-line-frac",
    "dup_line_char_frac": "dup-line-char-frac",
    "line_punct_ratio": "fineweb-line-punct-frac",
    "short_line_ratio": "fineweb-short-line-frac",
    "char_dup_ratio": "fineweb-dup-line-char-frac",
}
REASONS.update({f"top_{n}_gram": f"top-{n}-gram" for n in range(2, 5)})
REASONS.update({f"duplicated_{n}_n_grams": f"dup-{n}-gram" for n in range(5, 11)})


def filters(language):
    """Configure DataTrove to the recipes' thresholds and tokenizer."""
    # DataTrove uses >, so the adjacent lower float expresses >= here.
    # All ratios on these shards have denominators far below float precision.
    return {
        "repetition": GopherRepetitionFilter(language=language),
        "quality": GopherQualityFilter(language=language),
        "fineweb": _fineweb(language),
    }


def _fineweb(language, **overrides):
    options = {
        "stop_chars": (".", "?", "!"),
        "short_line_length": 29,
        "line_punct_thr": 0.12,
        "short_line_thr": nextafter(0.67, -inf),
        "char_duplicates_ratio": nextafter(0.10, -inf),
        "new_line_ratio": inf,
    }
    return FineWebQualityFilter(language=language, **(options | overrides))


def isolated_rejection(rule_id, text):
    """Run just one DataTrove predicate on a document with a defined score."""
    rule = rule_id.removesuffix("-v1")
    language = NativeWords()
    quality = {
        "min-words": ("min_doc_words", 50),
        "max-words": ("max_doc_words", 100_000),
        "min-word-length": ("min_avg_word_length", 3),
        "max-word-length": ("max_avg_word_length", 10),
        "hash-frac": ("max_symbol_word_ratio", 0.10),
        "ellipsis-frac": ("max_symbol_word_ratio", 0.10),
        "bullet-line-frac": ("max_bullet_lines_ratio", 0.90),
        "ellipsis-line-frac": ("max_ellipsis_lines_ratio", 0.30),
        "alpha-word-frac": ("max_non_alpha_words_ratio", 0.80),
        "min-stop-words": ("min_stop_words", 2),
    }
    if rule in quality:
        # DataTrove enables both symbol predicates together. Neutralize the
        # other numerator with standalone symbols, preserving the word count.
        if rule == "hash-frac":
            text = text.replace("...", ",,,").replace("…", ",")
        if rule == "ellipsis-frac":
            text = text.replace("#", "@")
        key, cutoff = quality[rule]
        options = dict.fromkeys(k for k, _ in quality.values())
        filter_ = GopherQualityFilter(language=language, **(options | {key: cutoff}))
    elif rule.startswith("fineweb-"):
        filter_ = _fineweb(
            language,
            line_punct_thr=0.12 if rule == "fineweb-line-punct-frac" else 0,
            short_line_thr=nextafter(0.67, -inf)
            if rule == "fineweb-short-line-frac"
            else inf,
            char_duplicates_ratio=nextafter(0.10, -inf)
            if rule == "fineweb-dup-line-char-frac"
            else inf,
        )
    else:
        options = {
            "dup_para_frac": 0.30 if rule == "dup-para-frac" else None,
            "dup_para_char_frac": 0.20 if rule == "dup-para-char-frac" else None,
            "dup_line_frac": 0.30 if rule == "dup-line-frac" else None,
            "dup_line_char_frac": 0.20 if rule == "dup-line-char-frac" else None,
            "top_n_grams": tuple(
                (n, t)
                for n, t in ((2, 0.20), (3, 0.18), (4, 0.16))
                if rule == f"top-{n}-gram"
            ),
            "dup_n_grams": tuple(
                (n, (20 - n) / 100) for n in range(5, 11) if rule == f"dup-{n}-gram"
            ),
        }
        filter_ = GopherRepetitionFilter(language=language, **options)
    return filter_.filter(Document(text=text, id="boundary")) is not True


def decisions(steps, orders, doc):
    """Apply each recipe in order, sharing block results on the same text."""
    outcomes = {}
    for recipe, order in orders.items():
        reason = None
        for name in order:
            if name not in outcomes:
                outcomes[name] = _reason(name, steps[name].filter(doc))
            reason = outcomes[name]
            if reason is not None:
                break
        yield recipe, reason


def _reason(name, result):
    if result is True:
        return None
    kept, reason = result
    if kept:
        raise ValueError(f"unexpected DataTrove return value: {result!r}")
    if reason == "empty":
        reason = "fineweb-nonblank-lines" if name == "fineweb" else "empty-text"
    else:
        reason = REASONS[reason]
    return f"{reason}-v1"


def measures(text):
    """Return exact raw numerators and denominators without calling Rust."""
    tokens = NativeWords().word_tokenize(text)
    words = [word for word in tokens if not set(word) <= PUNCTUATION_SET]
    all_lines = text.splitlines()
    fineweb_lines = [line for line in text.split("\n") if line.strip()]
    lengths = len(text)
    word_count = len(words)
    word_characters = sum(map(len, words))
    scores = {
        "min-words": (word_count, 1),
        "max-words": (word_count, 1),
        "min-word-length": (word_characters, word_count),
        "max-word-length": (word_characters, word_count),
        "hash-frac": (text.count("#"), len(tokens)),
        "ellipsis-frac": (text.count("...") + text.count("…"), len(tokens)),
        "bullet-line-frac": (
            sum(line.lstrip().startswith(("•", "-")) for line in all_lines),
            len(all_lines),
        ),
        "ellipsis-line-frac": (
            sum(line.rstrip().endswith(("...", "…")) for line in all_lines),
            len(all_lines),
        ),
        "alpha-word-frac": (
            sum(any(category(c).startswith("L") for c in token) for token in tokens),
            len(tokens),
        ),
        "min-stop-words": (
            len(set(tokens) & {"the", "be", "to", "of", "and", "that", "have", "with"}),
            1,
        ),
        "empty-text": (int(bool(text)), 1),
        "fineweb-nonblank-lines": (len(fineweb_lines), 1),
        "fineweb-line-punct-frac": (
            sum(line.endswith((".", "?", "!")) for line in fineweb_lines),
            len(fineweb_lines),
        ),
        "fineweb-short-line-frac": (
            sum(len(line) < 30 for line in fineweb_lines),
            len(fineweb_lines),
        ),
        "fineweb-dup-line-char-frac": (
            _duplicate_characters(Counter(fineweb_lines)),
            lengths - text.count("\n"),
        ),
    }
    for kind, pieces in (
        ("line", re.split(r"\n+", text)),
        ("para", re.split(r"\n{2,}", text.strip())),
    ):
        counts = Counter(pieces)
        scores[f"dup-{kind}-frac"] = (len(pieces) - len(counts), len(pieces))
        scores[f"dup-{kind}-char-frac"] = (_duplicate_characters(counts), lengths)
    for n in range(2, 5):
        grams = (" ".join(window) for window in zip(*(tokens[i:] for i in range(n))))
        top = Counter(grams).most_common(1)
        scores[f"top-{n}-gram"] = (len(top[0][0]) * top[0][1] if top else 0, lengths)
    for n in range(5, 11):
        # DataTrove's independently implemented greedy repeat counter.
        scores[f"dup-{n}-gram"] = (find_all_duplicate(tokens, n), lengths)
    return {
        f"{name}-v1": (num, den) if den else (None, None)
        for name, (num, den) in scores.items()
    }


def _duplicate_characters(counts):
    return sum(len(piece) * (count - 1) for piece, count in counts.items())


def starts_rejected(rule, numerator, denominator):
    """Compare a ratio to an exact cutoff, returning None if inapplicable."""
    if denominator is None:
        return None
    observed = numerator * rule["denominator"]
    cutoff = rule["numerator"] * denominator
    op = rule["comparison"]
    if op == "<":
        return observed < cutoff
    if op == ">":
        return observed > cutoff
    if op == ">=":
        return observed >= cutoff
    raise ValueError(f"unknown rule comparison: {op!r}")
