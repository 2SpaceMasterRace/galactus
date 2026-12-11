"""TRL pack_dataset(strategy="bfd_split") on the same document lengths (EOS included).

TRL's `bfd` truncates documents longer than seq_length; `bfd_split` cuts them
into seq_length pieces the way Ding et al. and galactus do, so it is the
like-for-like reference. TRL packs per `datasets.map` batch; one batch of
every row makes it a global BFD.

Usage: trl_compare.py <lengths.parquet> <seq_len> [rows]
"""

import json
import sys
import time

import numpy as np
import pyarrow as pa
import pyarrow.parquet as pq
from datasets import Dataset
from trl.data_utils import pack_dataset

lengths = (
    pq.read_table(sys.argv[1], columns=["n_tokens"])
    .column(0)
    .to_numpy()
    .astype(np.int64)
)
L = int(sys.argv[2])
if len(sys.argv) > 3:
    lengths = lengths[: int(sys.argv[3])]
items = lengths + 1  # one EOS per document
offsets = np.concatenate([[0], np.cumsum(items)])
if offsets[-1] >= 2**31:
    sys.exit("too many tokens for int32 list offsets")
values = pa.array(np.zeros(offsets[-1], np.int8))
ids = pa.ListArray.from_arrays(pa.array(offsets, pa.int32()), values)
ds = Dataset(pa.table({"input_ids": ids}))
t = time.perf_counter()
packed = pack_dataset(
    ds, seq_length=L, strategy="bfd_split", map_kwargs={"batch_size": len(ds)}
)
secs = time.perf_counter() - t
seq_lengths = packed.data.column("seq_lengths")
valid = int(pa.compute.sum(pa.compute.list_flatten(seq_lengths)).as_py())
rows = packed.num_rows
if valid != int(items.sum()):
    sys.exit(f"TRL lost tokens: {valid} of {int(items.sum())}")
print(
    json.dumps(
        {
            "tool": "trl.pack_dataset bfd_split",
            "docs": len(items),
            "valid_tokens": valid,
            "sequences": rows,
            "padding_pct": round(100 * (rows * L - valid) / (rows * L), 4),
            "min_sequences": -(-valid // L),
            "seconds": round(secs, 1),
        }
    )
)
