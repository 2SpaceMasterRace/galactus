"""Run the native CLI and independently verify R4 on two pinned crawl shards."""

# This is a test driver; its assertions must be enabled (see main).
# ruff: noqa: D103, S101

import argparse
import json
import subprocess
import tempfile
from collections import Counter, defaultdict
from concurrent.futures import ProcessPoolExecutor
from fractions import Fraction
from hashlib import file_digest, sha256
from importlib.metadata import distribution
from itertools import zip_longest
from pathlib import Path

import duckdb
import pyarrow as pa
import pyarrow.parquet as pq
from datatrove.data import Document
from reference import (
    NativeWords,
    decisions,
    filters,
    isolated_rejection,
    measures,
    starts_rejected,
)
from tokenizers import Tokenizer
from trafilatura import extract
from warcio.archiveiterator import ArchiveIterator

DATA = Path("data/demo")
WET = {
    "2024-51": (
        "CC-MAIN-20241201162023-20241201192023-00000",
        "6930d4f4ca0eca04194134f7402d4cc7e1bcc11c588cb6eb33c94e2be4c71cfc",
    ),
    "2024-46": (
        "CC-MAIN-20241101184224-20241101214224-00000",
        "68e2ae1ddf200b6ec5d0ccbe052995223634558ebef426f4e3ba22f71931cb5c",
    ),
}
WARC_SHA = "373444172476f97a9c7fd64e5faf0c736188f861fff133ef7fb8ce7b7bb1e845"
GPT2_SHA = "8414cab924d8b9b33013f0d221c5862f365ee9be39c5c2bfae8a5a9e970478a6"
DATATROVE = "9c0691e8a4f7f394046075fcb287875725cd6580"
FINEWEB = "fineweb-quality-v1"
GOPHER = "gopher-v1"
ORDERS = {
    FINEWEB: ("repetition", "quality", "fineweb"),
    GOPHER: ("quality", "repetition"),
}
DECISION_COLUMNS = ["doc_id", "kept", "reason", "numerator", "denominator"]


def dump(path, value):
    path.write_text(
        json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


def digest(path):
    with path.open("rb") as file:
        return file_digest(file, "sha256").hexdigest()


def rank(text):
    return sha256(text.encode("utf-8")).hexdigest()


def archive(crawl, suffix):
    return DATA / "common-crawl" / f"CC-MAIN-{crawl}" / (WET[crawl][0] + suffix)


def table_rows(path, columns=None):
    for batch in pq.ParquetFile(path).iter_batches(batch_size=128, columns=columns):
        yield from batch.to_pylist()


def decision_rows(run, audit=False):
    columns = DECISION_COLUMNS + (["rule_scores"] if audit else [])
    return table_rows(run / "decisions.parquet", columns)


def run_filter(binary, source, destination, *selection):
    destination.mkdir()
    text = run_cli(binary, "filter", source, destination, *selection)
    (destination / "terminal.txt").write_text(text, encoding="utf-8")
    (run,) = [path for path in destination.iterdir() if path.is_dir()]
    return run


def run_cli(binary, *args):
    try:
        return subprocess.run(
            [binary, *args], check=True, capture_output=True, text=True
        ).stdout
    except subprocess.CalledProcessError as error:
        raise RuntimeError(
            f"galactus {args[0]} failed (exit {error.returncode}): {error.stderr.strip()}"
        ) from error


def prepare_run(path, rows):
    """Emit the minimal completed text-run contract for a fixed demo subset."""
    path.mkdir()
    table = pa.Table.from_pylist(
        rows, schema=pa.schema([("doc_id", pa.string()), ("text", pa.string())])
    )
    pq.write_table(table, path / "documents.parquet")
    dump(
        path / "manifest.json",
        {"schema_version": 1, "documents": "documents.parquet", "rows": len(rows)},
    )
    return path


def verify_artifacts(source, output):
    with duckdb.connect() as db:
        db.from_parquet(str(source / "documents.parquet")).create_view("source")
        db.from_parquet(str(output / "documents.parquet")).create_view("survivors")
        db.from_parquet(str(output / "decisions.parquet")).create_view("decisions")
        counts = db.execute("""
            SELECT (SELECT count(*) FROM source),
                   (SELECT count(DISTINCT doc_id) FROM source),
                   (SELECT count(*) FROM decisions),
                   (SELECT count(DISTINCT doc_id) FROM decisions),
                   (SELECT count(*) FROM decisions WHERE kept),
                   (SELECT count(*) FROM survivors)
        """).fetchone()
        assert counts[0] == counts[1] == counts[2] == counts[3], counts
        assert counts[4] == counts[5], counts
        (inconsistent,) = db.execute(
            "SELECT count(*) FROM decisions WHERE kept <> (reason IS NULL)"
        ).fetchone()
        assert inconsistent == 0, inconsistent
        (differences,) = db.execute("""
            SELECT count(*) FROM (
              (SELECT doc_id FROM source EXCEPT SELECT doc_id FROM decisions)
              UNION ALL
              (SELECT doc_id FROM survivors EXCEPT SELECT doc_id FROM decisions WHERE kept)
            )
        """).fetchone()
        assert differences == 0, differences
        (changed,) = db.execute("""
            SELECT count(*) FROM (
              SELECT source.* FROM source JOIN decisions USING (doc_id) WHERE kept
              EXCEPT ALL SELECT * FROM survivors
            )
        """).fetchone()
        assert changed == 0, changed
    decisions = list(decision_rows(output))
    assert [row["doc_id"] for row in decisions] == [
        row["doc_id"] for row in table_rows(source / "documents.parquet", ["doc_id"])
    ]
    assert [row["doc_id"] for row in decisions if row["kept"]] == [
        row["doc_id"] for row in table_rows(output / "documents.parquet", ["doc_id"])
    ]


def compare_reference(source, outputs, directory):
    native = {
        recipe: {row["doc_id"]: row["reason"] for row in decision_rows(output)}
        for recipe, output in outputs.items()
    }
    configured = filters(NativeWords())
    stock_words = filters("eng")
    audit_ids = set(load(directory / "audit-ids.json"))
    mismatches = []
    stock_changes = []
    reasons = defaultdict(Counter)
    for item in table_rows(source / "documents.parquet", ["doc_id", "text"]):
        doc_id = item["doc_id"]
        doc = Document(text=item["text"], id=doc_id)
        stock = dict(decisions(stock_words, ORDERS, doc)) if doc_id in audit_ids else {}
        for recipe, expected in decisions(configured, ORDERS, doc):
            actual = native[recipe].pop(doc_id)
            if expected != actual:
                mismatches.append(
                    {
                        "recipe": recipe,
                        "doc_id": doc_id,
                        "reference": expected,
                        "native": actual,
                    }
                )
            if recipe in stock and stock[recipe] != expected:
                baseline = stock[recipe]
                stock_changes.append(
                    {
                        "recipe": recipe,
                        "doc_id": doc_id,
                        "same_cutoffs_spacy": baseline,
                        "same_cutoffs_native_words": expected,
                    }
                )
                reasons[recipe]["first_reason_changes"] += 1
                reasons[recipe]["keep_drop_flips"] += (baseline is None) != (
                    expected is None
                )
    assert not any(native.values()), "a native decision did not join to the WET input"
    dump(directory / "parity-mismatches.json", mismatches)
    dump(directory / "spacy-differences.json", stock_changes)
    assert not mismatches, (
        f"{len(mismatches)} parity mismatches: {directory / 'parity-mismatches.json'}"
    )
    return {
        "configured_mismatches": len(mismatches),
        "spacy_sample_rows": len(audit_ids),
        "spacy_differences": {recipe: dict(reasons[recipe]) for recipe in ORDERS},
    }


def score(row):
    return row["numerator"], row["denominator"]


def audit_and_boundaries(binary, source, output, directory):
    rules = {rule["id"]: rule for rule in load(output / "manifest.json")["rules"]}
    cutoffs = {rule_id: Fraction(*score(rule)) for rule_id, rule in rules.items()}
    sides = ("below", "at", "above")
    nearest = defaultdict(dict)
    ids = []
    for row in decision_rows(output, audit=True):
        doc_id = row["doc_id"]
        ids.append(doc_id)
        for observed in row["rule_scores"]:
            rule_id = observed["rule_id"]
            if observed["denominator"] is None:
                continue
            delta = Fraction(*score(observed)) - cutoffs[rule_id]
            side = "below" if delta < 0 else "above" if delta > 0 else "at"
            candidate = (abs(delta), doc_id, score(observed))
            if side not in nearest[rule_id] or candidate < nearest[rule_id][side]:
                nearest[rule_id][side] = candidate

    audit_ids = set(sorted(ids, key=rank)[:2000])
    boundary_ids = {
        doc_id for entries in nearest.values() for _, doc_id, _ in entries.values()
    }
    text_by_id = {
        row["doc_id"]: row["text"]
        for row in table_rows(source / "documents.parquet", ["doc_id", "text"])
        if row["doc_id"] in audit_ids or row["doc_id"] in boundary_ids
    }
    independent = {doc_id: measures(text) for doc_id, text in text_by_id.items()}
    tokenizer = Tokenizer.from_file(str(DATA / "r4/gpt2-tokenizer.json"))
    recovered = {rule_id: [] for rule_id in rules if rule_id.startswith("fineweb-")}
    review = defaultdict(list)
    for row in decision_rows(output, audit=True):
        doc_id = row["doc_id"]
        if doc_id not in audit_ids:
            continue
        failed = []
        for observed in row["rule_scores"]:
            rule_id = observed["rule_id"]
            expected = independent[doc_id][rule_id]
            assert score(observed) == expected, (
                doc_id,
                rule_id,
                score(observed),
                expected,
            )
            assert observed["rejected"] == starts_rejected(rules[rule_id], *expected), (
                doc_id,
                observed,
            )
            if observed["rejected"]:
                failed.append(rule_id)
        assert row["reason"] == next(iter(failed), None), row
        if len(failed) == 1 and failed[0] in recovered:
            tokens = len(
                tokenizer.encode(text_by_id[doc_id], add_special_tokens=False).ids
            )
            recovered[failed[0]].append({"doc_id": doc_id, "tokens": tokens})
            review[f"recovered:{failed[0]}"].append(doc_id)
        review["accepted" if row["kept"] else "rejected"].append(doc_id)

    # Keep text and labels apart. Neither file is needed to reconstruct the sample IDs.
    selected = {}
    for group, group_ids in review.items():
        for doc_id in sorted(group_ids, key=lambda key: rank(f"{group}:{key}"))[:12]:
            selected.setdefault(doc_id, []).append(group)
    blinded_order = sorted(selected, key=lambda doc_id: rank(f"r4-blind:{doc_id}"))
    labels = {
        row["doc_id"]: row for row in decision_rows(output) if row["doc_id"] in selected
    }
    dump(
        directory / "blind-review.json",
        [
            {"review_id": rank(f"r4-blind:{doc_id}"), "text": text_by_id[doc_id]}
            for doc_id in blinded_order
        ],
    )
    dump(
        directory / "review-key.json",
        [
            {
                "review_id": rank(f"r4-blind:{doc_id}"),
                **labels[doc_id],
                "groups": selected[doc_id],
            }
            for doc_id in blinded_order
        ],
    )
    dump(directory / "audit-ids.json", sorted(audit_ids, key=rank))
    dump(directory / "recovered.json", recovered)

    boundaries = {}
    with tempfile.TemporaryDirectory(dir=directory) as tmp:
        for rule_id, rule in rules.items():
            tolerance = Fraction(1, 100) if rule["denominator"] == 100 else Fraction(1)
            if rule_id in ("min-word-length-v1", "max-word-length-v1"):
                tolerance = Fraction(1, 10)
            candidates = {}
            for side in sides:
                entry = nearest[rule_id].get(side)
                if entry is None or entry[0] > tolerance:
                    continue
                _, doc_id, observation = entry
                assert independent[doc_id][rule_id] == observation, (
                    doc_id,
                    rule_id,
                    observation,
                )
                rejected = starts_rejected(rule, *observation)
                assert isolated_rejection(rule_id, text_by_id[doc_id]) == rejected, (
                    "isolated DataTrove mismatch",
                    rule_id,
                    doc_id,
                    observation,
                    rejected,
                )
                candidates[side] = {
                    "doc_id": doc_id,
                    "numerator": observation[0],
                    "denominator": observation[1],
                    "rejected": rejected,
                }
            if candidates:
                run = prepare_run(
                    Path(tmp) / rule_id,
                    [
                        {"doc_id": row["doc_id"], "text": text_by_id[row["doc_id"]]}
                        for row in candidates.values()
                    ],
                )
                isolated = run_filter(
                    binary,
                    run,
                    Path(tmp) / f"{rule_id}-result",
                    "--rules",
                    rule_id,
                    "--audit",
                )
                for expected, actual in zip_longest(
                    candidates.values(), decision_rows(isolated, audit=True)
                ):
                    assert expected is not None and actual is not None, (
                        rule_id,
                        expected,
                        actual,
                    )
                    assert expected["doc_id"] == actual["doc_id"] and expected[
                        "rejected"
                    ] == (not actual["kept"]), (rule_id, expected, actual)
                    assert score(expected) == score(actual["rule_scores"][0]), (
                        rule_id,
                        expected,
                        actual,
                    )
            boundaries[rule_id] = {
                side: candidates.get(side, "untested") for side in sides
            }
    dump(directory / "boundaries.json", boundaries)
    return {
        "verified_sides": sum(
            value != "untested"
            for cases in boundaries.values()
            for value in cases.values()
        ),
        "possible_sides": len(rules) * len(sides),
        "sample_rows": len(audit_ids),
        "recovered": {
            rule_id: {
                "documents": len(items),
                "gpt2_tokens": sum(row["tokens"] for row in items),
            }
            for rule_id, items in recovered.items()
        },
    }


def validate_crawl(binary, output, crawl):
    directory = output / crawl
    directory.mkdir()
    wet_file = archive(crawl, ".warc.wet.gz")
    checksum = digest(wet_file)
    assert checksum == WET[crawl][1], wet_file
    source = directory / "source"
    run_cli(binary, "ingest", wet_file, "--output", source)
    fineweb = run_filter(
        binary, source, directory / "fineweb", "--recipe", FINEWEB, "--audit"
    )
    fineweb_again = run_filter(
        binary,
        source,
        directory / "fineweb-b1024",
        "--recipe",
        FINEWEB,
        "--batch-rows",
        "1024",
        "--audit",
    )
    gopher = run_filter(binary, source, directory / "gopher", "--recipe", GOPHER)
    gopher_again = run_filter(
        binary,
        source,
        directory / "gopher-b1024",
        "--recipe",
        GOPHER,
        "--batch-rows",
        "1024",
    )
    for run in (fineweb, fineweb_again, gopher, gopher_again):
        verify_artifacts(source, run)
    for original, rerun, audit in (
        (fineweb, fineweb_again, True),
        (gopher, gopher_again, False),
    ):
        for left, right in zip_longest(
            decision_rows(original, audit), decision_rows(rerun, audit)
        ):
            assert left == right, (left, right)
    totals = {}
    for recipe, run in ((FINEWEB, fineweb), (GOPHER, gopher)):
        stats = load(run / "stats.json")
        totals[recipe] = {
            key: stats[key]
            for key in ("rows_read", "rows_kept", "rows_dropped", "funnel")
        }
    results = {
        "wet": str(wet_file),
        "sha256": checksum,
        "totals": totals,
        "audit": audit_and_boundaries(binary, source, fineweb, directory),
        "reference": compare_reference(
            source, {FINEWEB: fineweb, GOPHER: gopher}, directory
        ),
    }
    dump(directory / "summary.json", results)
    print(
        f"{crawl}: {totals[FINEWEB]['rows_read']:,} rows; zero configured DataTrove mismatches",
        flush=True,
    )
    return results


def extraction_comparison(binary, output):
    directory = output / "extraction"
    directory.mkdir()
    wet_file = archive("2024-51", ".warc.wet.gz")
    warc_file = archive("2024-51", ".warc.gz")
    assert digest(warc_file) == WARC_SHA, warc_file
    with wet_file.open("rb") as file:
        references = {
            record.rec_headers.get_header(
                "WARC-Refers-To"
            ): record.rec_headers.get_header("WARC-Record-ID")
            for record in ArchiveIterator(file)
            if record.rec_type == "conversion"
        }
    with warc_file.open("rb") as file:
        matched = {
            record.rec_headers.get_header("WARC-Record-ID")
            for record in ArchiveIterator(file)
            if record.rec_type == "response"
        } & references.keys()
    selected = set(sorted(matched, key=rank)[:256])
    selected_wet = {references[warc_id] for warc_id in selected}
    rows = {
        row["id"]: row
        for row in table_rows(
            output / "2024-51/source/documents.parquet", ["id", "doc_id", "text"]
        )
        if row["id"] in selected_wet
    }
    assert len(rows) == len(selected) == 256

    original = []
    extracted = []
    mapping = {}
    failures = []
    with warc_file.open("rb") as file:
        for record in ArchiveIterator(file):
            warc_id = record.rec_headers.get_header("WARC-Record-ID")
            if record.rec_type != "response" or warc_id not in selected:
                continue
            row = rows[references[warc_id]]
            doc_id = row["doc_id"]
            mapping[doc_id] = {"warc_id": warc_id, "wet_id": row["id"]}
            result = extract(
                record.content_stream().read(),
                favor_precision=True,
                include_comments=False,
                deduplicate=True,
            )
            if result is None or not result.strip():
                failures.append(doc_id)
                continue
            original.append({"doc_id": doc_id, "text": row["text"]})
            extracted.append({"doc_id": doc_id, "text": result})
    wet_output = run_filter(
        binary,
        prepare_run(directory / "wet", original),
        directory / "wet-filter",
        "--recipe",
        FINEWEB,
    )
    warc_output = run_filter(
        binary,
        prepare_run(directory / "warc", extracted),
        directory / "warc-filter",
        "--recipe",
        FINEWEB,
    )
    pairs = {
        wet["doc_id"]: {
            **mapping[wet["doc_id"]],
            "wet": wet["reason"],
            "warc": warc["reason"],
        }
        for wet, warc in zip(
            decision_rows(wet_output), decision_rows(warc_output), strict=True
        )
        if wet["doc_id"] == warc["doc_id"]
    }
    assert len(pairs) + len(failures) == len(mapping) == len(selected)
    dump(directory / "decisions.json", pairs)
    dump(
        directory / "extraction-failures.json",
        {doc_id: mapping[doc_id] for doc_id in failures},
    )
    return {
        "matched_captures": len(matched),
        "sample_rows": len(selected),
        "extraction_failures": len(failures),
        "keep_drop_flips": dict(
            Counter(
                "wet_keep_warc_drop" if row["wet"] is None else "wet_drop_warc_keep"
                for row in pairs.values()
                if (row["wet"] is None) != (row["warc"] is None)
            )
        ),
        "first_reason_changes": sum(
            row["wet"] != row["warc"] for row in pairs.values()
        ),
        "warc_sha256": WARC_SHA,
        "trafilatura": "1.11.0",
    }


def main():
    if not __debug__:
        raise RuntimeError("run this validation with Python assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--galactus", default="./target/release/galactus", type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    binary = args.galactus.resolve(strict=True)
    provenance = distribution("datatrove").read_text("direct_url.json")
    assert (
        provenance and json.loads(provenance)["vcs_info"]["commit_id"] == DATATROVE
    ), f"install DataTrove at {DATATROVE} from the validation requirements"
    assert digest(DATA / "r4/gpt2-tokenizer.json") == GPT2_SHA
    args.output.mkdir(parents=True)
    with ProcessPoolExecutor(max_workers=2) as pool:
        futures = {
            crawl: pool.submit(validate_crawl, binary, args.output, crawl)
            for crawl in WET
        }
        extraction = None
        results = {}
        for crawl, task in futures.items():
            results[crawl] = task.result()
            if crawl == "2024-51":
                extraction = extraction_comparison(binary, args.output)
    dump(
        args.output / "validation.json",
        {
            "datatrove": DATATROVE,
            "gpt2_tokenizer_sha256": GPT2_SHA,
            "crawls": results,
            "extraction": extraction,
        },
    )
    print(f"Saved {args.output / 'validation.json'}")


if __name__ == "__main__":
    main()
