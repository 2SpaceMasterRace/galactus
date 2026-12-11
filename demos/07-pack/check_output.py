"""Check a pack run's files against its input without using galactus code.

- every sequence: exactly L tokens, padding only at the tail, cu_seqlens =
  span starts + [valid], position_ids restart at 0 per span and are 0 on padding;
- spans tile each sequence from 0 and add up to its valid tokens;
- every document's spans are contiguous from 0 and total n_tokens + 1;
- a seeded sample of documents reassembles exactly from the sequences
  (input tokens followed by EOS).

Usage: check_output.py <pack run> <tokenize run> [sample docs]
"""

import json
import random
import sys
from pathlib import Path

import numpy as np
import pyarrow.compute as pc
import pyarrow.parquet as pq

run, tok_run = Path(sys.argv[1]), Path(sys.argv[2])
sample_n = int(sys.argv[3]) if len(sys.argv) > 3 else 2000
manifest = json.loads((run / "manifest.json").read_text())
L = manifest["options"]["seq_len"]
EOS, PAD = manifest["eos_id"], manifest["pad_id"]
problems = []

spans = pq.read_table(run / "spans.parquet")
seq = spans.column("sequence_id").to_numpy()
off = spans.column("seq_offset").to_numpy().astype(np.int64)
ln = spans.column("length").to_numpy().astype(np.int64)
doc_off = spans.column("doc_offset").to_numpy().astype(np.int64)
if not np.all(np.diff(seq) >= 0):
    sys.exit("spans must be sorted by sequence_id")

# Spans tile each sequence from 0.
starts = np.r_[True, seq[1:] != seq[:-1]]
group = np.cumsum(starts) - 1
first_index = np.flatnonzero(starts)
cum = np.cumsum(ln)
before = cum - ln - (cum - ln)[first_index][group]
if not np.array_equal(before, off):
    problems.append("spans do not tile their sequences")
valid_from_spans = np.add.reduceat(ln, first_index)

# Every document: spans contiguous from 0, total n + 1.
doc_ids = spans.column("doc_id")
order = pc.sort_indices(
    spans.select(["doc_id", "doc_offset"]),
    sort_keys=[("doc_id", "ascending"), ("doc_offset", "ascending")],
).to_numpy()
d_ids = doc_ids.take(order)
d_off, d_len = doc_off[order], ln[order]
d_start = np.r_[
    True,
    pc.not_equal(d_ids.slice(1), d_ids.slice(0, len(d_ids) - 1)).to_numpy(
        zero_copy_only=False
    ),
]
d_first = np.flatnonzero(d_start)
d_cum = np.cumsum(d_len)
d_before = d_cum - d_len - (d_cum - d_len)[d_first][np.cumsum(d_start) - 1]
if not np.array_equal(d_before, d_off):
    problems.append("a document's spans are not contiguous from 0")
doc_total = dict(
    zip(d_ids.take(d_first).to_pylist(), np.add.reduceat(d_len, d_first).tolist())
)

tok_file = pq.ParquetFile(tok_run / "tokens.parquet")
n_docs = 0
mismatch = 0
for g in range(tok_file.num_row_groups):
    t = tok_file.read_row_group(g, columns=["doc_id"])
    lens = pc.list_value_length(
        tok_file.read_row_group(g, columns=["tokens"]).column(0)
    ).to_numpy()
    for doc, n in zip(t.column(0).to_pylist(), lens.tolist()):
        n_docs += 1
        if doc_total.get(doc) != n + 1:
            mismatch += 1
if mismatch or n_docs != len(doc_total):
    problems.append(
        f"{mismatch} documents do not total n + 1; {n_docs} input vs {len(doc_total)} in spans"
    )

# Sequences: layout, padding, cu_seqlens, position_ids.
seq_file = pq.ParquetFile(run / "sequences.parquet")
rows = 0
span_cursor = 0
for g in range(seq_file.num_row_groups):
    t = seq_file.read_row_group(g)
    ids = t.column("sequence_id").to_numpy()
    valid = t.column("valid_tokens").to_numpy().astype(np.int64)
    tokens = t.column("tokens").combine_chunks()
    positions = t.column("position_ids").combine_chunks()
    cu = t.column("cu_seqlens").combine_chunks()
    if not np.all(pc.list_value_length(tokens).to_numpy() == L):
        problems.append(f"row group {g}: a sequence is not exactly L tokens")
    tok = tokens.flatten().to_numpy().reshape(-1, L)
    pos = positions.flatten().to_numpy().reshape(-1, L)
    cu_off = cu.offsets.to_numpy()
    cu_val = cu.flatten().to_numpy()
    for i in range(len(ids)):
        s = int(ids[i])
        if s != rows:
            problems.append(f"sequence_id {s} at row {rows}")
        v = int(valid[i])
        if v != valid_from_spans[s]:
            problems.append(f"sequence {s}: valid {v} vs spans {valid_from_spans[s]}")
        if not np.all(tok[i, v:] == PAD) or not np.all(pos[i, v:] == 0):
            problems.append(f"sequence {s}: tail is not padding with position 0")
        a, b = (
            first_index[s],
            first_index[s + 1] if s + 1 < len(first_index) else len(off),
        )
        expected_cu = np.r_[off[a:b], v]
        got_cu = cu_val[cu_off[i] : cu_off[i + 1]]
        if not np.array_equal(got_cu, expected_cu):
            problems.append(f"sequence {s}: cu_seqlens {got_cu[:5]}… vs spans")
        expected_pos = np.arange(v) - np.repeat(off[a:b], ln[a:b])
        if not np.array_equal(pos[i, :v], expected_pos):
            problems.append(f"sequence {s}: position_ids do not restart per span")
        rows += 1
    if len(problems) > 20:
        break

# Content: a seeded sample of documents reassembles exactly.
all_ids = list(doc_total)
sample = set(random.Random(0).sample(all_ids, min(sample_n, len(all_ids))))
want = {}
for g in range(tok_file.num_row_groups):
    t = tok_file.read_row_group(g)
    for doc, toks in zip(
        t.column("doc_id").to_pylist(), t.column("tokens").to_pylist()
    ):
        if doc in sample:
            want[doc] = toks + [EOS]
idx = [i for i, d in enumerate(doc_ids.to_pylist()) if d in sample]
need = {}
for i in idx:
    need.setdefault(int(seq[i]), []).append(i)
pieces = {d: [] for d in sample}
row_base = 0
for g in range(seq_file.num_row_groups):
    n = seq_file.metadata.row_group(g).num_rows
    hits = [s for s in range(row_base, row_base + n) if s in need]
    if hits:
        tok = (
            seq_file.read_row_group(g, columns=["tokens"])
            .column(0)
            .combine_chunks()
            .flatten()
            .to_numpy()
            .reshape(-1, L)
        )
        for s in hits:
            for i in need[s]:
                d = doc_ids[i].as_py()
                pieces[d].append(
                    (
                        int(doc_off[i]),
                        tok[s - row_base, off[i] : off[i] + ln[i]].tolist(),
                    )
                )
    row_base += n
bad = sum(1 for d in sample if [t for _, p in sorted(pieces[d]) for t in p] != want[d])
if bad:
    problems.append(f"{bad} of {len(sample)} sampled documents do not reassemble")

print(
    json.dumps(
        {
            "run": str(run),
            "sequences": rows,
            "spans": len(seq),
            "documents": len(doc_total),
            "sampled_documents_reassembled": len(sample) - bad,
            "problems": problems[:20],
        }
    )
)
sys.exit(1 if problems else 0)
