"""Measured reference microbenchmarks; correctness is checked before reporting."""

import os
import platform
import statistics
import sys
import threading
import time
from hashlib import sha256
from pathlib import Path

from galactus._convert import identity
from galactus._ingest import _extract, _fingerprint
from galactus._reference.dedup import exact
from galactus.errors import ConfigError, StageError
from galactus.types import Kept, Source

__all__ = ["measure_exact"]


def measure_exact(path: Path, *, repeats: int = 3) -> dict[str, object]:
    """Measure materialized reference exact dedup, including repeated-output checks.

    Input parsing is excluded from the measured kernel time and reported explicitly.
    RSS is sampled every 5 ms and may miss shorter peaks. This is not a native-core
    or competitor benchmark. Empty input is valid and has zero throughput.
    """
    import psutil

    if repeats < 1:
        raise ConfigError("benchmark repeats must be positive")
    if path.stat().st_size > 16_000_000:
        raise ConfigError(
            "reference microbenchmark is limited to 16 MB; use the isolated large-data harness"
        )
    source = Source(path=str(path))
    fingerprint = _fingerprint(source)
    documents = tuple(_extract(source, fingerprint))
    expected = tuple(dict.fromkeys(doc.text for doc in documents))
    durations: list[float] = []
    memory: list[int] = []
    process = psutil.Process()
    for _ in range(repeats):
        samples = [process.memory_info().rss]
        stop = threading.Event()

        def sample(stop: threading.Event = stop, samples: list[int] = samples) -> None:
            while not stop.wait(0.005):
                samples.append(process.memory_info().rss)

        sampler = threading.Thread(target=sample, daemon=True)
        sampler.start()
        start = time.perf_counter()
        try:
            result = tuple(
                doc.text
                for doc, decision in exact(documents)
                if isinstance(decision, Kept)
            )
            durations.append(time.perf_counter() - start)
        finally:
            stop.set()
            sampler.join()
            samples.append(process.memory_info().rss)
        if result != expected:
            raise StageError(
                "benchmark output differs from the independent first-occurrence oracle"
            )
        memory.append(max(samples))
    median = statistics.median(durations)
    output_digest = sha256(
        "".join(f"{len(t.encode())}:{t}" for t in expected).encode()
    ).hexdigest()
    return {
        "id": identity("benchmark-exact", "1", {"repeats": repeats}, (fingerprint,)),
        "engine": "galactus-reference",
        "operation": "exact UTF-8 dedup, first occurrence",
        "input_sha256": fingerprint,
        "input_bytes": path.stat().st_size,
        "input_documents": len(documents),
        "output_documents": len(expected),
        "output_sha256": output_digest,
        "correctness": "exact match to independent oracle",
        "timing_scope": "dedup kernel only; input materialized before timing",
        "runtime_seconds": durations,
        "median_seconds": median,
        "stdev_seconds": statistics.pstdev(durations),
        "documents_per_second": len(documents) / median if median else 0.0,
        "sampled_peak_rss_bytes": memory,
        "rss_sample_interval_seconds": 0.005,
        "python": sys.version,
        "platform": platform.platform(),
        "cpu": platform.processor(),
        "logical_cpus": os.cpu_count(),
        "processing_threads": 1,
    }
