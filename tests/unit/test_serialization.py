from galactus._convert import _canonical, _converter, canonical
from galactus.types import DocId, Document, Kept
from hypothesis import given
from hypothesis import strategies as st


@given(st.lists(st.text(max_size=50), max_size=20))
def test_reused_converter_preserves_canonical_bytes(texts):
    converter = _converter()
    for i, text in enumerate(texts):
        document = Document(id=DocId(str(i)), text=text, source="test")
        for value in (
            document,
            {"document": document, "decision": Kept()},
            (document,),
        ):
            assert _canonical(value, converter) == canonical(value)
        assert (
            converter.structure(converter.unstructure(document), Document) == document
        )
