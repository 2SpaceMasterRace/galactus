"""Decode every valid packed sequence with Hugging Face tokenizers."""

# ruff: noqa: S101
import argparse
import json
import mmap
import tempfile
from collections import defaultdict
from pathlib import Path

from pyarrow.parquet import ParquetFile
from tokenizers import Tokenizer


def manifest(run):
    """Read a run's commit manifest."""
    return json.loads((run / "manifest.json").read_text())


def write_texts(path, spool):
    """Spool UTF-8 once; keep only document byte ranges in the Python heap."""
    offsets = {}
    cursor = 0
    for batch in ParquetFile(path).iter_batches(
        batch_size=256, columns=["doc_id", "text"]
    ):
        for doc_id, text in zip(
            *[column.to_pylist() for column in batch.columns], strict=True
        ):
            data = text.encode()
            spool.write(data)
            offsets[doc_id] = cursor, len(data)
            cursor += len(data)
    spool.flush()
    return offsets


def read_spans(path):
    """Collect byte and token ranges in the stored sequence order."""
    turns = defaultdict(list)
    columns = [
        "sequence_id",
        "seq_offset",
        "length",
        "doc_id",
        "byte_start",
        "byte_end",
        "eos",
    ]
    for batch in ParquetFile(path).iter_batches(columns=columns):
        for row in batch.to_pylist():
            turns[row["sequence_id"]].append(
                (
                    row["seq_offset"],
                    row["length"],
                    row["doc_id"],
                    row["byte_start"],
                    row["byte_end"],
                    row["eos"],
                )
            )
    return turns


def expected_text(turns, text, offsets, eos, length):
    """Assemble one sequence from document bytes and explicit EOS markers."""
    pieces = []
    cursor = 0
    for seq_offset, tokens, doc_id, start, end, has_eos in turns:
        assert seq_offset == cursor, (doc_id, seq_offset, cursor)
        origin, size = offsets[doc_id]
        assert 0 <= start <= end <= size, (doc_id, start, end, size)
        pieces.append(text[origin + start : origin + end])
        if has_eos:
            pieces.append(eos)
        cursor += tokens
    assert cursor == length, (cursor, length)
    # A boundary can split a single UTF-8 character; the tokenizer's decoder
    # renders those partial bytes lossily, so decode the assembled bytes once.
    return b"".join(pieces).decode(errors="replace")


def main():
    """Compare every packed sequence with reconstructed text."""
    if not __debug__:
        raise SystemExit("run without Python optimization so assertions are enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("lineage", type=Path)
    args = parser.parse_args()
    chain = manifest(args.lineage)["chain"]
    pack = Path(chain[-1]["path"])
    packed = manifest(pack)
    input_run = Path(chain[-3]["path"])
    tokenizer = Tokenizer.from_file(str(pack / packed["tokenizer"]))
    eos = packed["options"]["eos"].encode()
    assert tokenizer.id_to_token(packed["eos_id"]).encode() == eos
    turns = read_spans(args.lineage / "spans.parquet")
    seen = valid_tokens = eos_count = 0
    with tempfile.TemporaryFile(dir=args.lineage.parent) as spool:
        offsets = write_texts(input_run / manifest(input_run)["documents"], spool)
        with mmap.mmap(spool.fileno(), 0, access=mmap.ACCESS_READ) as text:
            for batch in ParquetFile(pack / packed["sequences"]).iter_batches(
                batch_size=256, columns=["sequence_id", "tokens", "valid_tokens"]
            ):
                fields = [
                    batch.column(name).to_pylist()
                    for name in ("sequence_id", "tokens", "valid_tokens")
                ]
                sequences, tokens, lengths = fields
                valid = [ids[:size] for ids, size in zip(tokens, lengths, strict=True)]
                decoded = tokenizer.decode_batch(valid, skip_special_tokens=False)
                for seq, size, actual in zip(sequences, lengths, decoded, strict=True):
                    spans = turns.pop(seq)
                    expected = expected_text(spans, text, offsets, eos, size)
                    assert actual == expected, (seq, actual[:160], expected[:160])
                    eos_count += sum(span[-1] for span in spans)
                    seen += 1
                    valid_tokens += size
    assert seen == packed["rows"] and not turns, (seen, packed["rows"], len(turns))
    assert eos_count == len(offsets), (eos_count, len(offsets))
    print(
        json.dumps(
            {"decoded_sequences": seen, "valid_tokens": valid_tokens, "eos": eos_count}
        )
    )


if __name__ == "__main__":
    main()
