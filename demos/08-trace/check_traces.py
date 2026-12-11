"""Check CLI traces against DuckDB, the upstream Parquet files, and warcio."""

# ruff: noqa: S101
import argparse
import json
import random
import subprocess
from collections import defaultdict
from pathlib import Path

import duckdb
from warcio.archiveiterator import ArchiveIterator


def manifest(run):
    """Read a run's commit manifest."""
    return json.loads((run / "manifest.json").read_text())


def cli_trace(binary, lineage, *key):
    """Read a trace without previews so the fields compare directly."""
    return json.loads(
        subprocess.check_output(
            [binary, "trace", lineage, *key, "--json", "--preview", "0"]
        )
    )


def check_sources(documents, texts):
    """Seek to independently parsed WET records and compare their bytes."""
    for doc_id, doc in documents.items():
        path = Path(doc["source_path"])
        offset = doc["record_offset"]
        with path.open("rb") as source:
            source.seek(offset)
            records = ArchiveIterator(source)
            record = next(records)
            block = record.content_stream().read()
            assert record.rec_type == "conversion", (path, offset, record.rec_type)
            assert (
                record.rec_headers.get_header("WARC-Record-ID") == doc["record_id"]
            ), doc_id
            assert block == texts[doc_id].encode(), (doc_id, path, offset)
            assert records.get_record_length() == doc["record_length"], (path, offset)


def main():
    """Run the forward, reverse and source oracles."""
    if not __debug__:
        raise SystemExit("run without Python optimization so assertions are enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("lineage", type=Path)
    parser.add_argument("--binary", type=Path, default=Path("target/release/galactus"))
    args = parser.parse_args()
    chain = manifest(args.lineage)["chain"]
    ingest, pack = (Path(chain[index]["path"]) for index in (0, -1))
    tokenize_input = Path(chain[-3]["path"])
    sources = [source["path"] for source in manifest(ingest)["sources"]]

    with duckdb.connect() as db:
        # Materialize every row. DuckDB's joins run independently of Galactus's
        # point lookup, Parquet Bloom filters, and page-index selection.
        db.execute(
            "CREATE TEMP TABLE spans AS FROM read_parquet(?)",
            [str(args.lineage / "spans.parquet")],
        )
        db.execute(
            "CREATE TEMP TABLE lineage AS FROM read_parquet(?)",
            [str(args.lineage / "lineage.parquet")],
        )
        ids = [
            row[0]
            for row in db.execute(
                "SELECT DISTINCT sequence_id FROM spans ORDER BY 1"
            ).fetchall()
        ]
        sample = random.Random(8).sample(ids, 1_000)
        pairs = db.execute(
            """
            SELECT s.sequence_id, to_json(s), to_json(l)
            FROM spans s JOIN lineage l USING (doc_id)
            WHERE s.sequence_id IN (SELECT unnest(?))
            ORDER BY s.sequence_id, s.seq_offset
            """,
            [sample],
        ).fetchall()
        expected = defaultdict(lambda: ([], {}))
        documents = {}
        for sequence, span_json, doc_json in pairs:
            span = json.loads(span_json)
            doc = json.loads(doc_json)
            doc["source_path"] = sources[doc.pop("source_file")]
            doc["sequences"] = doc["sequences"] or []
            doc["source"] = None
            span["preview"] = ""
            spans, docs = expected[sequence]
            spans.append(span)
            docs[doc["doc_id"]] = doc
            documents[doc["doc_id"]] = doc

        for sequence in sample:
            actual = cli_trace(args.binary, args.lineage, str(sequence))
            spans, docs = expected[sequence]
            assert actual["sequence_id"] == sequence, actual
            assert actual["spans"] == spans, (sequence, actual["spans"], spans)
            assert actual["documents"] == list(docs.values()), (
                sequence,
                actual["documents"],
                docs,
            )

        # Cross-check 100 of the trace IDs against a full scan of the original
        # pack and stage outputs, rather than just the generated sidecars.
        scan_spans = defaultdict(list)
        db.execute(
            "CREATE TEMP TABLE packed_spans AS FROM read_parquet(?)",
            [str(pack / "spans.parquet")],
        )
        for sequence, span in db.execute(
            """
            SELECT sequence_id, to_json(p) FROM packed_spans p
            WHERE sequence_id IN (SELECT unnest(?))
            ORDER BY sequence_id, seq_offset
            """,
            [sample[:100]],
        ).fetchall():
            scan_spans[sequence].append(json.loads(span))
        scan_docs = {}
        for sequence in sample[:100]:
            spans, docs = expected[sequence]
            keys = ("sequence_id", "doc_id", "seq_offset", "doc_offset", "length")
            assert scan_spans[sequence] == [
                {key: s[key] for key in keys} for s in spans
            ], sequence
            scan_docs.update(docs)
        for doc_id, sequences in db.execute(
            """
            SELECT doc_id, list(DISTINCT sequence_id ORDER BY sequence_id)
            FROM packed_spans WHERE doc_id IN (SELECT unnest(?)) GROUP BY doc_id
            """,
            [list(scan_docs)],
        ).fetchall():
            assert scan_docs[doc_id]["sequences"] == sequences, doc_id
            reverse = cli_trace(args.binary, args.lineage, "--doc", doc_id)
            assert reverse["documents"] == [scan_docs[doc_id]], doc_id
            assert sorted({s["sequence_id"] for s in reverse["spans"]}) == sequences, (
                doc_id
            )

        decisions = defaultdict(list)
        for run, stage in enumerate(chain[1:-2], start=1):
            for doc_id, kept, reason, representative in db.execute(
                """
                SELECT doc_id, kept, reason, representative_doc_id FROM read_parquet(?)
                JOIN (SELECT unnest(?) AS doc_id) USING (doc_id)
                """,
                [str(Path(stage["path"]) / "decisions.parquet"), list(scan_docs)],
            ).fetchall():
                decisions[doc_id].append(
                    {
                        "stage": stage["operation"],
                        "run": run,
                        "kept": kept,
                        "reason": reason,
                        "representative_doc_id": representative,
                    }
                )
        for doc_id, doc in scan_docs.items():
            assert doc["decisions"] == decisions[doc_id], doc_id

        provenance = (
            "doc_id",
            "source_row",
            "record_id",
            "url",
            "record_offset",
            "record_length",
        )
        for row in db.execute(
            """
            SELECT doc_id, source_row, id, url, record_offset, record_length
            FROM read_parquet(?)
            JOIN (SELECT unnest(?) AS doc_id) USING (doc_id)
            """,
            [str(ingest / manifest(ingest)["documents"]), list(scan_docs)],
        ).fetchall():
            doc = scan_docs[row[0]]
            assert row == tuple(doc[field] for field in provenance), doc["doc_id"]

        text_path = tokenize_input / manifest(tokenize_input)["documents"]
        texts = {}
        for doc_id, row, text in db.execute(
            """
            SELECT doc_id, file_row_number, text
            FROM read_parquet(?, file_row_number=true)
            JOIN (SELECT unnest(?) AS doc_id) USING (doc_id)
            """,
            [str(text_path), list(documents)],
        ).fetchall():
            assert documents[doc_id]["input_row"] == row, doc_id
            assert documents[doc_id]["text_bytes"] == len(text.encode()), doc_id
            texts[doc_id] = text
        check_sources(documents, texts)

    print(
        json.dumps(
            {
                "duckdb_traces": len(sample),
                "upstream_full_scan_sequences": len(scan_spans),
                "reverse_lookups": len(scan_docs),
                "warcio_records": len(documents),
                "seed": 8,
            }
        )
    )


if __name__ == "__main__":
    main()
