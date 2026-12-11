"""Packing simulation on real token counts: concat-and-chunk, FFD, BFD, online best-fit with K open bins.

Item = document tokens + 1 EOS. Documents whose item exceeds L are cut into L-sized
chunks (each its own full sequence) plus a remainder that is packed (Ding et al. 2024).
Prints one JSON object per (L, algorithm, K).
"""

import json
import math
import sys
import time

import numpy as np
import pyarrow.parquet as pq
from sortedcontainers import SortedList

n = (
    pq.read_table(sys.argv[1], columns=["n_tokens"])
    .column(0)
    .to_numpy()
    .astype(np.int64)
)
items_all = n + 1  # EOS after every document
T = int(items_all.sum())
Ls = [int(x) for x in sys.argv[2].split(",")]
Ks = [int(x) for x in sys.argv[3].split(",")]


def report(L, algo, K, seqs, split_docs, lost, secs):
    """Print one JSON result row."""
    lb = math.ceil(T / L)
    print(
        json.dumps(
            {
                "L": L,
                "algo": algo,
                "K": K,
                "sequences": seqs,
                "padding_pct": round(100 * (seqs * L - T) / (seqs * L), 4),
                "split_docs": split_docs,
                "lost_context_tokens": lost,
                "lost_context_pct": round(100 * lost / T, 3),
                "gap": seqs - lb,
                "gap_pct": round(100 * (seqs - lb) / lb, 4),
                "sim_seconds": round(secs, 2),
            }
        ),
        flush=True,
    )


def ding_split(L):
    """Full L-pieces, remainders, split documents and lost-context tokens."""
    full = items_all // L
    rem = items_all % L
    long = items_all > L
    # A document of exactly k*L has no remainder; it still splits if k > 1.
    split_docs = int(long.sum())
    lost = int((items_all[long] - L).sum())
    return int(full.sum()), rem[rem > 0], split_docs, lost


def concat_chunk(L):
    """Sequences, split documents and lost-context tokens for concatenation."""
    ends = np.cumsum(items_all)
    starts = ends - items_all
    first_boundary = (starts // L + 1) * L
    crossed = ends > first_boundary
    lost = int((ends[crossed] - first_boundary[crossed]).sum())
    return math.ceil(T / L), int(crossed.sum()), lost


class MaxTree:
    """Segment tree over bin index holding remaining capacity; finds leftmost bin with rem >= s."""

    def __init__(self, size):
        self.n = 1
        while self.n < size:
            self.n *= 2
        self.t = [0] * (2 * self.n)

    def set(self, i, v):
        """Set bin `i` to room `v`."""
        i += self.n
        t = self.t
        t[i] = v
        i //= 2
        while i:
            t[i] = max(t[2 * i], t[2 * i + 1])
            i //= 2

    def leftmost(self, s):
        """Leftmost bin with room >= `s`, or -1."""
        t = self.t
        if t[1] < s:
            return -1
        i = 1
        while i < self.n:
            i = 2 * i if t[2 * i] >= s else 2 * i + 1
        return i - self.n


def ffd(L, rem):
    """First-Fit-Decreasing bin count for remainders `rem`."""
    order = np.sort(rem)[::-1].tolist()
    tree = MaxTree(len(order))
    bins = 0
    for s in order:
        b = tree.leftmost(s)
        if b < 0:
            b = bins
            bins += 1
            tree.set(b, L - s)
        else:
            tree.set(b, tree.t[b + tree.n] - s)
    return bins


def bfd(L, rem):
    """Best-Fit-Decreasing bin count for remainders `rem`."""
    order = np.sort(rem)[::-1].tolist()
    # Bins by remaining capacity; a fresh bin is opened only when nothing fits.
    open_bins = SortedList()  # (remaining, bin_id)
    bins = 0
    for s in order:
        i = open_bins.bisect_left((s, -1))
        if i == len(open_bins):
            r = L - s
            bid = bins
            bins += 1
        else:
            r0, bid = open_bins.pop(i)
            r = r0 - s
        if r > 0:
            open_bins.add((r, bid))
    return bins


def online(L, rem_in_order, K):
    """Input order; at most K open bins; full bins close at once; on overflow flush the fullest."""
    open_bins = SortedList()
    bins = 0
    for s in rem_in_order:
        i = open_bins.bisect_left((s, -1))
        if i < len(open_bins):
            r0, bid = open_bins.pop(i)
            r = r0 - s
        else:
            if len(open_bins) == K:
                open_bins.pop(
                    0
                )  # fullest open bin (least remaining, lowest id) is emitted
            r = L - s
            bid = bins
            bins += 1
        if r > 0:
            open_bins.add((r, bid))
    return bins


for L in Ls:
    t = time.perf_counter()
    seqs, split_docs, lost = concat_chunk(L)
    report(L, "concat_chunk", None, seqs, split_docs, lost, time.perf_counter() - t)

    full, rem, split_docs, lost = ding_split(L)
    t = time.perf_counter()
    report(
        L, "bfd", None, full + bfd(L, rem), split_docs, lost, time.perf_counter() - t
    )
    t = time.perf_counter()
    report(
        L, "ffd", None, full + ffd(L, rem), split_docs, lost, time.perf_counter() - t
    )

    # Remainders in input order for the online packer.
    r_all = items_all % L
    in_order = r_all[r_all > 0].tolist()
    for K in Ks:
        t = time.perf_counter()
        report(
            L,
            "online_bf",
            K,
            full + online(L, in_order, K),
            split_docs,
            lost,
            time.perf_counter() - t,
        )
