"""Measure streaming stages on a reproducible corpus; no native speed claim."""

import argparse
import json
import logging
import platform
import sys
import time
from pathlib import Path
from tempfile import TemporaryDirectory

from galactus.client import ServiceClient
from galactus.ops import Scorer, WordCount
from galactus.server._analytics import _query
from galactus.types import Source


def main() -> None:
    """Measure the bounded reference pipeline and verify output counts."""
    parser = argparse.ArgumentParser()
    parser.add_argument("--documents", type=int, default=50_000)
    parser.add_argument("--output", type=Path, default=Path("evidence/scale.json"))
    args = parser.parse_args()
    if args.documents < 2 or args.documents > 50_000 or args.documents % 2:
        raise SystemExit(
            "--documents must be even and in 2..50000 (the reference backend corpus limit)"
        )
    with TemporaryDirectory(prefix="galactus-scale-") as temp:
        root = Path(temp)
        source = root / "input.jsonl"
        with source.open("w") as stream:
            for i in range(args.documents):
                stream.write(
                    json.dumps(
                        {
                            "id": str(i),
                            "text": f"Document {i // 2} contains deterministic sample text for streaming verification.",
                        }
                    )
                    + "\n"
                )
        started = time.perf_counter()
        with ServiceClient(root / "store", backend="reference") as service:
            with service.run("streaming scale") as data:
                raw = data.ingest(Source(path=str(source)))
                clean = data.exact_dedup(raw)
                scorers: frozendict[str, Scorer] = frozendict(words=WordCount())
                scored = data.score(clean, scorers)
                result = data.select(scored, "words >= 5").result()
            if result.count != args.documents // 2:
                raise RuntimeError("scale oracle disagrees with exact dedup output")
            query_started = time.perf_counter()
            summary = json.loads(
                _query(
                    service._store,
                    result.id,
                    "SELECT count(*) AS n, min(characters) AS minimum, max(characters) AS maximum FROM documents",
                    "json",
                )
            )
            query_seconds = time.perf_counter() - query_started
            if summary[0]["n"] != result.count:
                raise RuntimeError("analytical summary disagrees with persisted output")
            stages = [
                json.loads(str(row[0]))
                for row in service._store.query(
                    "SELECT stats FROM stages ORDER BY ordinal"
                )
            ]
            samples = service._store.query(
                "SELECT count(*),max(peak_rss_bytes) FROM metrics"
            )[0]
            args.output.parent.mkdir(parents=True, exist_ok=True)
            args.output.write_text(
                json.dumps(
                    {
                        "scope": "reference ingest/exact-dedup/score/select + full-corpus analytical aggregation",
                        "input_documents": args.documents,
                        "input_bytes": source.stat().st_size,
                        "output_documents": result.count,
                        "correctness_verified": True,
                        "elapsed_seconds": time.perf_counter() - started,
                        "query_seconds": query_seconds,
                        "summary": summary,
                        "metric_samples": samples[0],
                        "peak_rss_bytes": samples[1],
                        "stages": stages,
                        "python": sys.version,
                        "platform": platform.platform(),
                        "limitations": "No near-dedup, BPE, native core or competitor comparison in this measurement.",
                    },
                    indent=2,
                )
                + "\n"
            )
            logging.getLogger(__name__).info(
                "Verified %s input documents, %s output documents",
                args.documents,
                result.count,
            )


if __name__ == "__main__":
    logging.basicConfig(level=logging.INFO)
    main()
