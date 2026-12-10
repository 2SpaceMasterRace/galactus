"""Isolated toolkit adapters for equivalent nonempty-ASCII filtering microbenchmarks.

These adapters exercise real toolkit APIs, not the full distributed pipelines.
Imports and input loading are outside timing; object construction is inside.
Pinned toolkit APIs are validated by run_validation.py; see results/validation/REPORT.md.
"""

import argparse
import importlib
import importlib.metadata
import json
import os
import platform
import re
import resource
import statistics
import sys
import time
from collections.abc import Callable
from hashlib import sha256
from pathlib import Path

__all__: list[str] = []


def _adapter(engine: str) -> Callable[[tuple[str, ...]], tuple[bool, ...]]:
    if engine == "galactus-reference":
        module = importlib.import_module("galactus.ops")
        data = importlib.import_module("galactus.types")
        scorer = module.WordCount()

        def galactus(texts: tuple[str, ...]) -> tuple[bool, ...]:
            return tuple(
                bool(
                    scorer(
                        data.Document(
                            id=data.DocId(str(i)), text=text, source="benchmark"
                        )
                    )
                    > 0
                )
                for i, text in enumerate(texts)
            )

        return galactus
    if engine == "datatrove":
        module = importlib.import_module("datatrove.pipeline.filters")
        data = importlib.import_module("datatrove.data")
        selector = module.LambdaFilter(lambda doc: len(doc.text) > 0)

        def datatrove(texts: tuple[str, ...]) -> tuple[bool, ...]:
            return tuple(
                bool(selector.filter(data.Document(id=str(i), text=text)))
                for i, text in enumerate(texts)
            )

        return datatrove
    if engine == "dolma":
        module = importlib.import_module("dolma.taggers.length")
        data = importlib.import_module("dolma.core.data_types")
        dolma_scorer = module.CharLengthV1()

        def dolma(texts: tuple[str, ...]) -> tuple[bool, ...]:
            return tuple(
                bool(
                    dolma_scorer.predict(
                        data.Document(source="benchmark", id=str(i), text=text)
                    )
                    .spans[0]
                    .score
                    > 0
                )
                for i, text in enumerate(texts)
            )

        return dolma
    if engine == "data-juicer":
        module = importlib.import_module("data_juicer.ops.filter.text_length_filter")
        constants = importlib.import_module("data_juicer.utils.constant")
        selector = module.TextLengthFilter(min_len=1, max_len=sys.maxsize)

        def juicer(texts: tuple[str, ...]) -> tuple[bool, ...]:
            batch = {"text": list(texts), constants.Fields.stats: [{} for _ in texts]}
            return tuple(
                bool(value)
                for value in selector.process_batched(
                    selector.compute_stats_batched(batch)
                )
            )

        return juicer
    if engine == "nemo-curator":
        module = importlib.import_module("nemo_curator.stages.text.filters.heuristic")
        selector = module.WordCountFilter(min_words=1, max_words=sys.maxsize)

        def nemo(texts: tuple[str, ...]) -> tuple[bool, ...]:
            return tuple(
                bool(selector.keep_document(selector.score_document(text)))
                for text in texts
            )

        return nemo
    raise ValueError(f"unknown benchmark engine: {engine}")


def _main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "engine",
        choices=(
            "galactus-reference",
            "datatrove",
            "dolma",
            "data-juicer",
            "nemo-curator",
        ),
    )
    parser.add_argument("input", type=Path)
    parser.add_argument("--repeats", type=int, default=5)
    parser.add_argument("--warmup", type=int, default=1)
    args = parser.parse_args()
    if args.repeats < 1 or args.warmup < 0:
        raise ValueError("repeats must be positive and warmup nonnegative")
    payload = args.input.read_bytes()
    texts = tuple(json.loads(line)["text"] for line in payload.splitlines())
    # Restriction makes nonempty-character and nonempty-word decisions equivalent.
    if any(
        not isinstance(text, str)
        or re.fullmatch(r"(?:[A-Za-z0-9]+(?: [A-Za-z0-9]+)*)?", text) is None
        for text in texts
    ):
        raise ValueError(
            "this benchmark requires empty or single-space-separated ASCII alphanumeric text"
        )
    expected = tuple(bool(text) for text in texts)
    adapter = _adapter(args.engine)
    for _ in range(args.warmup):
        if adapter(texts) != expected:
            raise RuntimeError("toolkit warmup disagrees with the independent oracle")
    times = []
    output: tuple[bool, ...] = ()
    for _ in range(args.repeats):
        start = time.perf_counter()
        output = adapter(texts)
        times.append(time.perf_counter() - start)
        if output != expected:
            raise RuntimeError(
                "toolkit output disagrees with the independent oracle; no timing result accepted"
            )
    median = statistics.median(times)
    result = {
        "engine": args.engine,
        "operation": "nonempty ASCII document filter",
        "scope": "in-process kernel microbenchmark; imports and input parsing excluded",
        "input_sha256": sha256(payload).hexdigest(),
        "input_bytes": len(payload),
        "input_documents": len(texts),
        "output_documents": sum(expected),
        "output_sha256": sha256(bytes(output)).hexdigest(),
        "decisions_checked_per_repeat": len(output),
        "warmup_runs": args.warmup,
        "correctness": "exact verified",
        "runtime_seconds": times,
        "median_seconds": median,
        "stdev_seconds": statistics.pstdev(times),
        "documents_per_second": len(texts) / median if median else 0,
        "peak_process_rss_bytes": resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
        * (1 if sys.platform == "darwin" else 1024),
        "processing_threads": 1,
        "cpu_affinity": sorted(os.sched_getaffinity(0))
        if hasattr(os, "sched_getaffinity")
        else None,
        "isolation": os.environ.get("GALACTUS_BENCH_ISOLATION", "not recorded"),
        "container_image": None,
        "thread_environment": {
            key: os.environ.get(key)
            for key in ("OMP_NUM_THREADS", "OPENBLAS_NUM_THREADS", "MKL_NUM_THREADS")
        },
        "python": sys.version,
        "platform": platform.platform(),
        "packages": {
            distribution.metadata["Name"]: distribution.version
            for distribution in importlib.metadata.distributions()
        },
    }
    sys.stdout.write(json.dumps(result, sort_keys=True) + "\n")


if __name__ == "__main__":
    _main()
