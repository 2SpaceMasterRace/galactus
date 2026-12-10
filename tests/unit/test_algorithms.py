from itertools import pairwise, product

import attrs
import pytest
from galactus._convert import canonical, decode_document, decode_event, identity
from galactus._reference.bpe import ByteBPE, _merge, train
from galactus._reference.dedup import deduplicate, exact, jaccard, shingles, signature
from galactus._reference.pack import pack
from galactus.errors import ConfigError
from galactus.ops import AlphaRatio, WordCount, compile_predicate
from galactus.types import (
    BPEParams,
    DocId,
    Document,
    Dropped,
    Kept,
    MinHashParams,
    PackParams,
    Progress,
    RunFailed,
    RunId,
    Sample,
    Segment,
    Source,
    StageFinished,
    StageStarted,
    StageStats,
)
from hypothesis import given
from hypothesis import strategies as st


def doc(text, i=0):
    return Document(id=DocId(str(i)), text=text, source="test")


@given(st.lists(st.text(max_size=80), max_size=10))
def test_exact_matches_first_occurrence(texts):
    result = [
        d.text
        for d, decision in exact(doc(t, i) for i, t in enumerate(texts))
        if isinstance(decision, Kept)
    ]
    assert result == list(dict.fromkeys(texts))


@given(st.text(max_size=80))
def test_bpe_unicode_lossless(text):
    model = train((text,), BPEParams(vocab_size=268, min_frequency=1))
    encoded = model.encode(text)
    assert model.decode(encoded) == text
    offsets = model.offsets(encoded)
    assert sum(end - start for start, end in offsets) == len(text.encode())
    assert not offsets or offsets[0][0] == 0
    assert all(a[1] == b[0] for a, b in pairwise(offsets))
    assert train((text,), BPEParams(vocab_size=268, min_frequency=1)) == model


@given(
    st.lists(st.binary(max_size=50), max_size=8),
    st.integers(min_value=1, max_value=30),
    st.booleans(),
)
def test_pack_preserves_all_tokens_and_offsets(values, length, eos):
    documents = tuple(
        Document(
            id=DocId(str(i)),
            text="",
            source="test",
            tokens=tuple(v),
            byte_offsets=tuple((k, k + 1) for k in range(len(v))),
        )
        for i, v in enumerate(values)
    )
    packed = tuple(
        pack(documents, PackParams(sequence_length=length, add_eos=eos), "artifact")
    )
    expected = [
        token for d in documents for token in d.tokens + ((257,) if eos else ())
    ]
    actual = [token for seq in packed for token in seq.tokens[: seq.valid_tokens]]
    assert actual == expected
    for seq in packed:
        assert len(seq.tokens) == length
        assert sum(s.end - s.start for s in seq.segments) == seq.valid_tokens
        for segment in seq.segments:
            original = documents[int(segment.doc_id)].tokens + ((257,) if eos else ())
            assert (
                seq.tokens[segment.start : segment.end]
                == original[segment.doc_token_start : segment.doc_token_end]
            )


def test_algorithms_edges():
    assert list(pack((), PackParams(), "a")) == []
    assert train((), BPEParams()).merges == ()
    assert train(("",), BPEParams()).merges == ()
    assert jaccard(frozenset(), frozenset()) == 1
    assert shingles("ONE two", 5) == frozenset({"one\x1ftwo"})
    assert len(signature(frozenset(), MinHashParams())) == 64
    decisions = list(
        deduplicate(
            (doc("a b c", 0), doc("a b c", 1), doc("x y z", 2)),
            MinHashParams(shingle_size=1),
        )
    )
    assert [type(d) for _, d in decisions] == [Kept, Dropped, Kept]
    assert decisions[1][1].cluster == "0"
    d = Document(
        id=DocId("d"),
        text="",
        source="s",
        tokens=(1, 2, 3),
        byte_offsets=((0, 1), (1, 2), (2, 3)),
    )
    assert (
        list(pack((d,), PackParams(sequence_length=5, drop_remainder=True), "a")) == []
    )
    assert WordCount()(doc("")) == AlphaRatio()(doc("")) == 0


def test_merge_exhaustive_against_string_replacement():
    # Independent C-level string replacement checks left-to-right, nonoverlapping merges.
    for length in range(6):
        for tokens in product(range(3), repeat=length):
            source = "".join(map(str, tokens))
            for pair in product(range(3), repeat=2):
                expected = tuple(map(int, source.replace("".join(map(str, pair)), "9")))
                assert _merge(tokens, (pair[0], pair[1]), 9) == expected


@pytest.mark.parametrize(
    "factory",
    [
        lambda: Source(path=""),
        lambda: Source(path="x", max_document_bytes=0),
        lambda: MinHashParams(threshold=0),
        lambda: MinHashParams(bands=0),
        lambda: BPEParams(vocab_size=257),
        lambda: PackParams(sequence_length=0),
        lambda: ByteBPE(merges=((999, 1),)),
        lambda: ByteBPE().decode((-1,)),
        lambda: Segment(
            doc_id=DocId("x"), start=1, end=0, doc_token_start=0, doc_token_end=1
        ),
        lambda: StageStats(processed=1),
        lambda: StageStats(kept=-1),
        lambda: Document(id=DocId(""), text="", source=""),
        lambda: Document(
            id=DocId("x"), text="", source="", scores=frozendict(x=float("nan"))
        ),
        lambda: canonical(float("inf")),
    ],
)
def test_invalid_domain_values(factory):
    with pytest.raises(ConfigError):
        factory()


@pytest.mark.parametrize(
    "expression",
    [
        "__import__('os')",
        "x.__class__",
        "x[0]",
        "x + 1",
        "x > 'oops'",
        "x >",
        "x" * 5000,
    ],
)
def test_filter_rejects_unsafe_input(expression):
    with pytest.raises(ConfigError):
        compile_predicate(expression)


def test_filter_semantics():
    d = attrs.evolve(doc(""), scores=frozendict(words=4.0, alpha=0.7))
    for expression in [
        "2 <= words < 10",
        "alpha > 0.5 and words != 5",
        "False or True",
        "not False",
    ]:
        assert compile_predicate(expression)(d)
    assert not compile_predicate("words < 1")(d)
    with pytest.raises(ConfigError, match="unknown score"):
        compile_predicate("missing > 1")(d)


def test_scorer_entrypoint(monkeypatch):
    from importlib.metadata import EntryPoint

    from galactus.ops import load_scorer

    monkeypatch.setattr("galactus.ops.entry_points", lambda **_: ())
    with pytest.raises(ConfigError):
        load_scorer("missing")
    monkeypatch.setattr(
        "galactus.ops.entry_points",
        lambda **_: (
            EntryPoint(
                name="words", value="galactus.ops:WordCount", group="galactus.scorers"
            ),
        ),
    )
    assert load_scorer("words")(doc("one two")) == 2


def test_canonical_and_events():
    assert identity("x", "1", {"a": 1, "b": 2}, ()) == identity(
        "x", "1", {"b": 2, "a": 1}, ()
    )
    assert identity("x", "1", {}, ()) != identity("x", "2", {}, ())
    assert decode_document(__import__("json").loads(canonical(doc("café")))) == doc(
        "café"
    )
    run = RunId("r")
    events = (
        StageStarted(run_id=run, stage="x", artifact_id="a"),
        Progress(run_id=run, stage="x", stats=StageStats()),
        StageFinished(run_id=run, stage="x", artifact_id="a", stats=StageStats()),
        Sample(run_id=run, stage="x", doc_id=DocId("d"), text="", decision=Kept()),
        Sample(
            run_id=run,
            stage="x",
            doc_id=DocId("d"),
            text="",
            decision=Dropped(reason="empty"),
        ),
        RunFailed(run_id=run, stage="x", message="failed"),
    )
    for event in events:
        assert decode_event(canonical(event)) == event
    with pytest.raises(ConfigError):
        decode_event('{"tag":"unknown"}')
