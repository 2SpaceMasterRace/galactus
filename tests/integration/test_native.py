import pytest
from galactus._reference.bpe import train
from galactus._reference.dedup import deduplicate, exact
from galactus._reference.pack import pack
from galactus.types import BPEParams, DocId, Document, MinHashParams, PackParams
from hypothesis import given
from hypothesis import strategies as st

pytestmark = pytest.mark.integration


@given(st.lists(st.text(max_size=30), max_size=8))
def test_native_reference_parity(texts):
    core = pytest.importorskip(
        "galactus._core", reason="teammate-owned Rust bindings were not supplied"
    )
    docs = tuple(
        Document(id=DocId(str(i)), text=text, source="test")
        for i, text in enumerate(texts)
    )
    assert list(core.exact(iter(docs))) == list(exact(iter(docs)))
    params = MinHashParams(bands=4, rows=2)
    assert list(core.deduplicate(iter(docs), params)) == list(
        deduplicate(iter(docs), params)
    )
    settings = BPEParams(vocab_size=265)
    model = train(iter(texts), settings)
    assert core.train(iter(texts), settings) == model
    for text in texts:
        assert core.encode(model, text) == model.encode(text)
    assert list(core.pack(iter(docs), PackParams(), "parity")) == list(
        pack(iter(docs), PackParams(), "parity")
    )
