"""Token counts for R5 survivors with the pinned o200k_harmony tokenizer.

Writes doc_id, ordinal (input order) and n_tokens (no EOS) to lengths.parquet.
"""

import sys
import time

import pyarrow as pa
import pyarrow.parquet as pq
from tokenizers import Tokenizer

docs, tok_path, out = sys.argv[1:4]
tok = Tokenizer.from_file(tok_path)
f = pq.ParquetFile(docs)
ids, lens = [], []
t0 = time.perf_counter()
nbytes = 0
for g in range(f.metadata.num_row_groups):
    t = f.read_row_group(g, columns=["doc_id", "text"])
    texts = t.column("text").to_pylist()
    nbytes += sum(len(s.encode()) for s in texts)
    enc = tok.encode_batch_fast(texts, add_special_tokens=False)
    ids.extend(t.column("doc_id").to_pylist())
    lens.extend(len(e.ids) for e in enc)
    print(
        f"group {g + 1}/{f.metadata.num_row_groups} docs {len(lens):,}", file=sys.stderr
    )
dt = time.perf_counter() - t0
pq.write_table(
    pa.table(
        {
            "doc_id": pa.array(ids, pa.string()),
            "ordinal": pa.array(range(len(ids)), pa.uint32()),
            "n_tokens": pa.array(lens, pa.uint32()),
        }
    ),
    out,
)
total = sum(lens)
print(
    f"docs {len(lens):,} tokens {total:,} bytes {nbytes:,} bytes/token {nbytes / total:.3f} seconds {dt:.1f}"
)
