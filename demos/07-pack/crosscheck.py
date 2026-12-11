"""Compare HF tokenizers against tiktoken o200k_harmony on a seeded sample; print length stats."""

import random
import sys

import numpy as np
import pyarrow.parquet as pq
import tiktoken
from tokenizers import Tokenizer

docs, tok_path, lengths = sys.argv[1:4]
hf = Tokenizer.from_file(tok_path)
tk = tiktoken.get_encoding("o200k_harmony")
f = pq.ParquetFile(docs)
rng = random.Random(7)
groups = rng.sample(range(f.metadata.num_row_groups), 20)
texts = []
for g in groups:
    col = f.read_row_group(g, columns=["text"]).column("text").to_pylist()
    texts += rng.sample(col, 100)
mismatch = 0
for s in texts:
    a = hf.encode(s, add_special_tokens=False).ids
    b = tk.encode_ordinary(s)
    mismatch += a != b
print(f"tiktoken check: {len(texts)} docs, {mismatch} differ")

n = pq.read_table(lengths, columns=["n_tokens"]).column(0).to_numpy()
print("docs", len(n), "tokens", int(n.sum()), "empty", int((n == 0).sum()))
for q in (1, 10, 25, 50, 75, 90, 99, 99.9):
    print(f"p{q} {int(np.percentile(n, q))}")
print("max", int(n.max()), "mean", round(float(n.mean()), 1))
for L in (2048, 4096, 8192):
    long = n + 1 > L
    print(
        f"L={L}: docs > L-1 {int(long.sum())} ({long.mean():.2%}), tokens in them {(n[long] + 1).sum() / (n + 1).sum():.2%}"
    )
