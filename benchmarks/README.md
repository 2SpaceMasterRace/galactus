# Reproducible measurements

The measured reference exact-dedup result is in `../evidence/benchmark.json`.
It is a tiny kernel microbenchmark, **not evidence of large-corpus throughput**.
It verifies first-occurrence text output against an independent oracle before
accepting any measurement. Peak RSS is sampled every 5 ms, so short peaks may be missed.

```sh
PYTHONPATH=python uv run python -m galactus.cli benchmark examples/demo.jsonl --root .demo --repeats 5
```

The four external adapters exercise real toolkit APIs on the same restricted
nonempty-document filtering task. DataTrove uses LambdaFilter, Dolma uses its
CharLengthV1 tagger, Data-Juicer uses its batched TextLengthFilter, and NeMo Curator
uses WordCountFilter. Empty strings or ASCII words separated by single spaces are
required; the runner rejects all other inputs. On this domain all four have exactly
the same acceptance predicate. This measures API/kernel overhead, not equivalent
full distributed pipelines or MinHash speed. Results from executed validation are now included in `results/validation/REPORT.md`.

All four pinned adapters have been executed against the actual installed toolkits.
The local validation uses separate Python 3.11 environments and Linux user/network
namespaces, with sequential execution and one CPU affinity. Docker remains absent;
these results are **not** a completed Docker/image-digest or full-pipeline benchmark.
See `results/validation/summary.json` for all decisions, timing samples and limitations.

Local reproduction on Linux, after creating the recorded environments:

```sh
PYTHONPATH=python uv run python benchmarks/run_validation.py --count 10000 --repeats 7
```

Install each toolkit's frozen `results/validation/ENGINE.requirements.txt` in its
own `.bench-envs/ENGINE` environment using Python 3.11. NeMo uses CPU-only PyTorch;
its lock requires the official https://download.pytorch.org/whl/cpu index in addition
to PyPI. DataTrove additionally needs regex for its imported filter package, and
Data-Juicer needs ray imported by its base package. Both are included in the snapshots.
Keep Galactus on Python 3.15. Environment versions are checked before and after each
engine so dependency auto-installation cannot silently alter an accepted measurement.
An API mismatch or incorrect decision fails rather than invoking substitute code.
The Docker reproduction below remains available for the final specified setup.

Build one image per toolkit with a base image pinned by digest and a package pinned
by version (datatrove, dolma, py-data-juicer, nemo-curator respectively):

```sh
docker build -f benchmarks/Dockerfile --build-arg BASE_IMAGE="$REVIEWED_PYTHON_IMAGE_DIGEST" --build-arg TOOLKIT_SPEC="$PINNED_TOOLKIT_PACKAGE" -t galactus-bench-datatrove .
docker image inspect --format '{{.Id}}' galactus-bench-datatrove
```

Choose an appropriate supported Python base independently for each toolkit. Put the
four immutable image IDs in a local JSON object, with keys `datatrove`, `dolma`,
`data-juicer`, `nemo-curator`, then run:

```sh
uv run python benchmarks/run_containers.py images.json --count 10000 --repeats 5
```

Containers run without a network, with one CPU and a 4 GiB limit. Reports retain
input/output hashes, software versions, process peak RSS, repeat timings, variability
and correctness. The measured interval excludes imports and loading. Process RSS
includes the interpreter and toolkit imports. Failed runs contain no invented timing.
Broader dedup/tokenization/packing competitor adapters and large-data experiments
remain future work and must be aligned on algorithm semantics before comparison.

Primary API references:

- https://github.com/huggingface/datatrove
- https://github.com/allenai/dolma/blob/main/python/dolma/taggers/length.py
- https://datajuicer.github.io/data-juicer/en/v1.6.0/_modules/data_juicer/ops/filter/text_length_filter.html
- https://docs.nvidia.com/nemo/curator/v26.09/nemo-curator/nemo_curator/stages/text/filters/heuristic/string
