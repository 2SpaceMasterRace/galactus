import pytest
from galactus._reference.bpe import ByteBPE


@pytest.mark.benchmark
def test_bpe_encode_benchmark(benchmark):
    model = ByteBPE(merges=((97, 98), (258, 258)))
    text = "abab" * 100
    result = benchmark(lambda: model.encode(text))
    assert model.decode(result) == text
