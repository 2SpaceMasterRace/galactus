import json
from pathlib import Path

import pytest
from galactus.client import ServiceClient
from galactus.errors import (
    ArtifactNotFound,
    ConfigError,
    IntegrationUnavailable,
    StageError,
)
from galactus.executor import gather
from galactus.lineage import LineageClient
from galactus.ops import WordCount
from galactus.recipe import Recipe, execute_recipe
from galactus.types import BPEParams, PackParams, Source


def test_full_pipeline_and_cache(service, source, tmp_path):
    benchmark = tmp_path / "bench.txt"
    benchmark.write_text("benchmark secret answer forty two\n")
    recipe = Recipe(
        source=source.path,
        benchmark_paths=(str(benchmark),),
        ngram=3,
        vocab_size=270,
        sequence_length=16,
    )
    first = execute_recipe(service, recipe)
    second = execute_recipe(service, recipe)
    assert first == second
    records = service._store.query("SELECT stats FROM stages")
    flags = [json.loads(row[0])["cache_hit"] for row in records]
    assert flags == [False] * 10 + [True] * 10
    trace = LineageClient(service)
    seq = trace.sequence(first, 0)
    assert seq.valid_tokens == 16
    for segment in seq.segments:
        history = trace.document(segment.doc_id, first.id)
        assert history[0].operation == "ingest"
        assert history[-1].operation == "tokenize"
        assert history[0].document.original_id in ("a", "c")
        assert seq.id in trace.references(segment.doc_id, first.id)
    assert len(trace.runs(first.id)) == 2
    with pytest.raises(ArtifactNotFound):
        trace.sequence(first, first.count)


def test_cache_source_change_and_corruption(service, source):
    with service.run() as data:
        first = data.ingest(source).result()
    path = service._store.path(first.id) / "rows.parquet"
    old = path.read_bytes()
    path.write_bytes(b"corrupt")
    with pytest.raises(ArtifactNotFound):
        list(service.documents(first))
    with service.run() as data:
        restored = data.ingest(source).result()
    assert restored == first
    assert path.read_bytes() == old
    Path(source.path).write_text('{"id":"new","text":"changed"}\n')
    with service.run() as data:
        changed = data.ingest(source).result()
    assert changed.id != first.id


def test_incomplete_manifest_and_bounded_preview(service, tmp_path):
    path = tmp_path / "large.jsonl"
    path.write_text(json.dumps({"text": "word " * 5000}) + "\n")
    with service.run() as data:
        reference = data.ingest(Source(path=str(path))).result()
    preview = service._store.preview(reference.id)[0]
    assert len(preview["text_preview"]) == 240
    assert preview["characters"] == 25000
    manifest_path = service._store.path(reference.id) / "manifest.json"
    manifest = json.loads(manifest_path.read_text())
    manifest["checksums"] = {}
    manifest_path.write_text(json.dumps(manifest))
    with pytest.raises(ArtifactNotFound):
        service._store.manifest(reference.id)
    with service.run() as data:
        assert data.ingest(Source(path=str(path))).result() == reference


def test_empty_and_mixing(service, tmp_path):
    path = tmp_path / "empty.txt"
    path.write_text("")
    with service.run() as data:
        empty = data.ingest(Source(path=str(path), format="text"))
        mixed = data.mix((empty,), (0.0,))
        tok = data.train_tokenizer(mixed, BPEParams())
        shards = data.pack(mixed, tok, PackParams(sequence_length=2)).result()
        assert shards.count == 0
        assert tuple(shards) == ()
        assert len(empty.result()) == 0
        assert gather(empty) == (empty.result(),)
    assert gather() == ()


def test_duplicate_ids_failure_is_recorded(service, tmp_path):
    path = tmp_path / "bad.jsonl"
    path.write_text('{"id":"x","text":"one"}\n{"id":"x","text":"two"}\n')
    with pytest.raises(StageError, match="duplicate ID"), service.run() as data:
        data.ingest(
            Source(path=str(path))
        )  # even unobserved future failures must fail the run
    assert service._store.query("SELECT status FROM runs")[0][0] == "failed"
    assert not list(service._store.artifacts.iterdir())


@pytest.mark.parametrize(
    "contents",
    [
        b"not json",
        b'{"text": 123}\n',
        b"\xff\xfe",
        b"[]",
        b"{}",
        b'{"text":"x","unknown":true}',
        b'{"text":"x","id":7}',
        b'{"text":"x","url":false}',
        b'{"text":"x","metadata":null}',
        b'{"text":"x","metadata":{"k":7}}',
    ],
)
def test_malformed_inputs(service, tmp_path, contents):
    path = tmp_path / "bad"
    path.write_bytes(contents)
    with pytest.raises(StageError), service.run() as data:
        data.ingest(Source(path=str(path)))


def test_html_text_and_size_limit(service, tmp_path):
    path = tmp_path / "test.html"
    path.write_text("<p>Hello &amp; world</p><script>hidden</script><p>next</p>")
    with service.run() as data:
        dataset = data.ingest(Source(path=str(path), format="html")).result()
    text = next(service.documents(dataset)).text
    assert "hidden" not in text and "Hello & world" in text
    with pytest.raises(StageError), service.run() as data:
        data.ingest(Source(path=str(path), max_document_bytes=2))
    with pytest.raises(ConfigError), service.run() as data:
        data.ingest(Source(path=str(tmp_path / "missing")))


def test_scorers_mix_and_drop_tail(service, source):
    with service.run() as data:
        ds = data.ingest(source)
        scored = data.score(ds, frozendict(words=WordCount()))
        filtered = data.select(scored, "words > 0")
        mixed = data.mix((filtered, filtered), (1.0, 1.0)).result()
        assert mixed.count == 4
        tok = data.train_tokenizer(mixed, BPEParams(vocab_size=258))
        shards = data.pack(
            mixed, tok, PackParams(sequence_length=10000, drop_remainder=True)
        ).result()
        assert len(shards) == 0
        assert service._store.manifest(shards.id)["discarded_tail_tokens"] > 0
        with pytest.raises(ConfigError):
            data.score(ds, frozendict(bad=lambda d: 1.0))
        with pytest.raises(ConfigError):
            data.mix((ds,), (2.0,))
        with pytest.raises(ConfigError):
            data.decontaminate(ds, (), ngram=0)
    with pytest.raises(ConfigError):
        data.ingest(source)


def test_lock_and_native_fail_explicitly(service, tmp_path):
    with pytest.raises(StageError, match="already open"):
        ServiceClient(service._store.root, backend="reference")
    with pytest.raises(IntegrationUnavailable):
        ServiceClient(tmp_path / "native")
    with pytest.raises(ConfigError):
        ServiceClient(tmp_path / "bad", reference_max_bytes=0)
    with pytest.raises(ArtifactNotFound):
        service._store.manifest("../../etc/passwd")


def test_run_context_failure_and_restart(tmp_path):
    root = tmp_path / "store"
    with ServiceClient(root, backend="reference") as service:
        with pytest.raises(ValueError, match="user error"), service.run():
            raise ValueError("user error")
        service._store.execute(
            "INSERT INTO runs VALUES ('interrupted','x','running','{}',0,NULL,NULL)"
        )
        (service._store.artifacts / ".pending-crash").mkdir()
    with ServiceClient(root, backend="reference") as service:
        assert (
            service._store.query("SELECT status FROM runs WHERE id='interrupted'")[0][0]
            == "interrupted"
        )
        assert not (service._store.artifacts / ".pending-crash").exists()


@pytest.mark.limit_memory("200 MB")
def test_streaming_arrow_batches(service, tmp_path):
    path = tmp_path / "many.jsonl"
    with path.open("w") as stream:
        for i in range(1000):
            stream.write(
                json.dumps({"id": str(i), "text": "streaming data " * 20}) + "\n"
            )
    with service.run() as data:
        result = data.ingest(Source(path=str(path))).result()
    assert result.count == sum(1 for _ in service.documents(result)) == 1000
