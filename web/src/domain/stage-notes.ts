import type { Stage } from "./stage.ts";

/**
 * What each stage does and why, in two or three sentences. Opens every stage
 * notebook. General method only: numbers about a run are generated from its
 * events, never written here.
 */
export const stageNotes: { readonly [S in Stage]: string } = {
  extract:
    "Extraction pulls the primary text out of each raw record, normalises its encoding and fields, and maps it onto the shared document schema. Records with no usable text are dropped here, so this stage sets the size of everything downstream.",
  dedup:
    "Deduplication removes exact URL and content duplicates, then near-duplicates: each document becomes a set of shingles, MinHash and locality-sensitive hashing find pairs above a similarity threshold, and connected components turn those pairs into clusters. One document per cluster is kept.",
  filters:
    "Filters apply quality rules in order of cost: cheap deterministic checks for length, repetition, punctuation and character mix run first, and language and learned quality classifiers run only on what survives. Each decision is recorded so thresholds can be changed without reprocessing.",
  decontam:
    "Decontamination looks for overlap between training documents and evaluation benchmarks, so a model's scores are not inflated by having seen the test. Documents with overlapping n-grams are removed and reported.",
  mix: "Mixing combines sources with explicit, versioned weights instead of whatever proportions the raw data happened to have. It changes which documents are used how often, not their text.",
  tokenize:
    "Tokenization turns text into token IDs with a byte-level BPE vocabulary trained on the corpus. Tokens per document vary by source, which matters for how a token budget is spent.",
  pack: "Packing concatenates tokenized documents into fixed-length training sequences with as little padding and truncation as possible, while keeping document boundaries and lineage for every segment.",
};
