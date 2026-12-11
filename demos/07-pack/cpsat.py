"""Exact optimum (OR-Tools CP-SAT) vs galactus pack on samples of real document lengths.

For each seeded sample of N documents (real o200k_harmony lengths of the R5
survivors), build a tiny tokenize run with tokens of exactly those lengths,
run `galactus pack` with every strategy, and solve the same bin packing
exactly. Documents longer than L are cut the Ding way in both, so the solver
packs the same pieces: full L-pieces are their own sequences, remainders are
items.

Usage: cpsat.py <galactus binary> <lengths.parquet> <tokenizer.json> <work dir> [samples] [docs]
"""

import json
import random
import shutil
import subprocess
import sys
from pathlib import Path

import pyarrow as pa
import pyarrow.parquet as pq
from ortools.sat.python import cp_model

L = 4096
binary, lengths_path, tokenizer, work = sys.argv[1:5]
samples = int(sys.argv[5]) if len(sys.argv) > 5 else 20
docs = int(sys.argv[6]) if len(sys.argv) > 6 else 200
work = Path(work)
lengths = pq.read_table(lengths_path, columns=["n_tokens"]).column(0).to_pylist()


def tokens_run(path: Path, lens):
    """Write a tokenize run whose documents have exactly `lens` tokens."""
    path.mkdir(parents=True)
    offsets = [0]
    for n in lens:
        offsets.append(offsets[-1] + n)
    values = pa.array([2] * offsets[-1], pa.uint32())
    tokens = pa.ListArray.from_arrays(pa.array(offsets, pa.int32()), values).cast(
        pa.list_(pa.field("item", pa.uint32(), nullable=False))
    )
    table = pa.table({"doc_id": [f"d{i}" for i in range(len(lens))], "tokens": tokens})
    pq.write_table(table, path / "tokens.parquet")
    shutil.copy(tokenizer, path / "tokenizer.json")
    (path / "manifest.json").write_text(
        json.dumps(
            {
                "schema_version": 1,
                "operation": "tokenize",
                "tokenizer": "tokenizer.json",
                "tokens": "tokens.parquet",
                "rows": len(lens),
            }
        )
    )


def galactus(run: Path, strategy: str) -> int:
    """Pack `run` with `strategy` and return the sequence count."""
    out = run.parent / f"{run.name}-{strategy}"
    subprocess.run(
        [binary, "pack", str(run), str(out), "--no-cache", "--strategy", strategy],
        check=True,
        capture_output=True,
    )
    (child,) = list(out.iterdir())
    return json.loads((child / "stats.json").read_text())["sequences"]


def optimum(lens, upper: int):
    """Minimum sequences for the Ding pieces of `lens` (EOS included)."""
    full, items = 0, []
    for n in lens:
        total = n + 1
        full += total // L
        if total % L:
            items.append(total % L)
    bins = upper - full
    model = cp_model.CpModel()
    x = [
        [model.NewBoolVar(f"x{i}_{b}") for b in range(bins)] for i in range(len(items))
    ]
    y = [model.NewBoolVar(f"y{b}") for b in range(bins)]
    for i in range(len(items)):
        model.AddExactlyOne(x[i])
    for b in range(bins):
        model.Add(sum(items[i] * x[i][b] for i in range(len(items))) <= L * y[b])
        if b + 1 < bins:
            model.Add(y[b] >= y[b + 1])
    lower = -(-sum(items) // L)
    model.Add(sum(y) >= lower)
    model.Minimize(sum(y))
    solver = cp_model.CpSolver()
    solver.parameters.max_time_in_seconds = 120
    solver.parameters.num_workers = 8
    status = solver.Solve(model)
    return full + int(solver.ObjectiveValue()), full + lower, solver.StatusName(status)


if work.exists():
    shutil.rmtree(work)
rows = []
for s in range(samples):
    lens = random.Random(s).sample(lengths, docs)
    run = work / f"sample-{s:02d}"
    tokens_run(run, lens)
    got = {
        strategy: galactus(run, strategy)
        for strategy in ("best-fit", "bfd", "ffd", "chunk")
    }
    opt, lower, status = optimum(lens, max(got["best-fit"], got["bfd"]))
    row = dict(
        sample=s,
        docs=docs,
        tokens=sum(lens) + docs,
        lower=lower,
        optimum=opt,
        status=status,
        **got,
    )
    rows.append(row)
    print(json.dumps(row), flush=True)
(work / "cpsat.jsonl").write_text("".join(json.dumps(r) + "\n" for r in rows))
