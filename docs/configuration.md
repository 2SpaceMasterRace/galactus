# Configuration and troubleshooting

The CLI accepts a strict JSON recipe; `examples/recipe.json` is runnable. Extra
fields and wrong types are rejected. The source and benchmark paths resolve from
the process working directory. Native mode is the default. Use --reference only
when intentionally running the correctness backend.

| Field | Default | Meaning |
| --- | --- | --- |
| source | required | Local source filename |
| format | jsonl | jsonl, text or html |
| name | pipeline | Run display label |
| min_words | 2 | Minimum Unicode word count |
| min_alpha_ratio | 0.2 | Letters / non-space characters |
| benchmark_paths | empty | Local UTF-8 benchmark files, one record per line |
| ngram | 13 | Word n-gram length for contamination matching |
| vocab_size | 300 | Requested BPE vocabulary, at least 258 |
| max_train_bytes | 1000000 | Deterministic training-prefix byte budget |
| sequence_length | 128 | Tokens per packed sequence |
| seed | 0 | MinHash and mixing seed |
| threshold | 0.8 | Exact Jaccard threshold on LSH candidates |

JSONL documents require `text`; optional `id`, `url`, `metadata` are supported.
Unknown fields are rejected. IDs must be strings and unique within a source.
The SDK exposes additional stage settings in `types.py`.

If native mode says `_core` is missing, integrate and build the Rust workspace or
choose reference mode explicitly. If the store is locked, close the other writer
or serve from its existing ServiceClient. The server is not a second concurrent
DuckDB writer. If cached checksums fail, rerun the producing recipe; corrupt
directories are quarantined and incomplete writes are never reused.

If a document exceeds the 8 MB record default, choose a larger Source limit
deliberately; one document and its tokenized representation must fit in memory.
Reference corpus budget errors require a smaller input or the native implementation.
UTF-8 errors and duplicate IDs include source location; repair the data and rerun.

To integrate live monitoring in one process, construct `create_app(service)` while
the existing service runs work. Call `service.events()` for an independent durable
local cursor. Its three methods are send, recv and recv_timeout. The caller must
keep the service alive while consuming.
