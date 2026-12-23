# Optional embedding retrieval

Embedding retrieval is an opt-in companion to the deterministic lexical
indexes. It is disabled by default; a default build has no HTTP dependency and
never calls a model.

## Configuration

```toml
[embeddings]
enabled = false          # explicit --semantic still works when false
model = "qwen3-embedding:4b"
weight = 1.0             # semantic share of the normalized blend (measured)
max_chars = 2000         # per embedded document/symbol text
```

Build with `--features ollama` (or `unsloth`) to compile the loopback embedder.
`context index --embeddings` writes the index; `context query --semantic`
reranks with it. Without the feature the CLI reports that semantic retrieval
requires an `ollama` build instead of silently disabling it.

The index is keyed by `(source, title, line_start)`, the same identity hybrid
results carry. Entries are derived from the semantic symbol index and the
documentation index, so a vector can never introduce a match that no index
contains.

## Measured results (2026-12-23, Apple M5 Max, 48 GiB, qwen3-embedding:4b)

### Documentation corpus, 33 files, 8 labeled queries (offline BM25/cosine/RRF)

| Retriever | MRR | recall@3 |
|---|---|---|
| lexical BM25 | 0.875 | 1.00 |
| embedding semantic | 0.938 | 1.00 |
| equal-weight RRF hybrid | 0.938 | 1.00 |

The corpus was too easy to separate the retrievers; embedding did not clearly
justify itself.

### Harness source corpus, 169 files / 499 chunks, 10 labeled queries

| Retriever | MRR | recall@1 | recall@3 |
|---|---|---|---|
| lexical BM25 | 0.416 | 0.18 | 0.25 |
| embedding semantic | **0.652** | **0.32** | **0.47** |
| equal-weight RRF hybrid | 0.493 | 0.18 | 0.43 |

Embedding retrieval was clearly better on source code, while equal-weight RRF
was worse than semantic alone because the weaker lexical list injected noise.
This is why fusion is an explicit weighted blend rather than plain RRF.

### Real Context Engine (temp copy of this workspace, real CLI)

Lexical code retrieval initially scored MRR 0.000 for natural-language queries:
`SemanticIndex::search` matched the whole lowercased query as a substring of a
symbol name or signature, so a multi-word query could never match code. The
query is now split into identifier parts (`HybridRetriever` -> `hybrid`,
`retriever`) and scored against names, file paths, signatures, and doc
summaries, with an exact-name bonus.

After that fix and after embedding hits entered the candidate union, disjoint
tuning/evaluation splits (5+5 labeled queries) gave:

| Mode | tuning MRR | eval MRR | eval recall@10 |
|---|---|---|---|
| lexical (no `--semantic`) | 0.022 | 0.644 | 0.60 |
| weighted w=0.5 | 0.106 | 0.567 | 0.73 |
| weighted w=0.7 | 0.169 | 0.567 | 0.73 |
| weighted w=0.9 | 0.189 | 0.850 | 0.83 |
| weighted w=1.0 | 0.429 | 0.700 | 0.83 |

The splits disagree: tuning prefers 1.0, evaluation prefers 0.9, and at 0.7
evaluation is below lexical. With five queries per split this is not enough
evidence to call any weight universally optimal; 1.0 is only the tuning-split
optimum. Embedding stays opt-in and disabled by default.

Deterministic routing now skips the embedding call for single-token
identifier queries (`HybridRetriever`, `E0308`, `axvora::core`) and path
queries (`context/retrieval.rs`, `Cargo.toml`): they are served by the lexical
indexes, avoiding a ~1.9 s model call with no measured ranking loss.

Exact-symbol checks: `HybridRetriever` ranked 1 lexically and semantically;
`fuse_embedding` ranked 1 lexically and 2 semantically; the path query
`context/retrieval.rs` ranked 4 lexically and 3 semantically.

### Resource measurements

| Property | Measured |
|---|---|
| Index build (first, legacy migration) | 2621 entries, 2560 dims, 116 s |
| Incremental rebuild (unchanged source) | 2621 reused, 0 embedded, 1.48 s |
| Storage | 139 MB legacy JSON -> 26 MB binary (5.3x smaller) |
| Query cost | ~1.5 s warm (index load + query embedding) |
| Resident models | qwen3-embedding 8 GB + muse-glimmer 17 GB of 48 GB |

The legacy JSON index is migrated on first `--embeddings` run (all entries are
re-embedded because legacy entries carry no fingerprints) and removed after the
binary save. Float32 is the baseline; Float16 and Int8 have not been evaluated.

## Incremental and compact index

The index is one versioned binary file: magic `AXEMB001`, a little-endian
`u32` header length, a JSON header (schema, model, dimensions, entries with a
SHA-256 fingerprint of the embedded text, payload length and digest), then raw
little-endian `f32` vectors.

- Reuse requires the same key, text fingerprint, and model.
- Changed or new chunks are embedded in bounded batches of 8.
- Deleted keys are dropped; a model change rebuilds everything.
- Nothing is written when nothing changed.
- Saves are atomic (temp file + `sync_all` + rename).
- Load rejects bad magic, unsupported schema, length mismatches, digest
  mismatches, truncated payloads, and non-finite values.
- Query vectors are checked against the index model and dimensions.

## Verified local model capabilities

| Model | Role | Measured |
|---|---|---|
| `muse-glimmer-1.5:30b-nvfp4` | local coding | 32.5B, 1M ctx, ~62 tok/s decode |
| `mimo-v2.6:latest` | reflection | 9.4B, 262k ctx, 115 tok in 1.5 s |
| `qwen3-embedding:4b` | embeddings | 4B, 40,960 ctx, 2560 dims |
| `d3.1-nano:latest` | typed decisions only | 2.2B; no chat/generate, `/v1/systemone` works |

`d3.1-nano` must not be assigned free-text summarization: it only supports the
typed decision endpoint.

## Open work

- Expand the labeled query set before trusting any weight; the two splits
  currently disagree.
- Cover compiler-error, architecture/dependency, requirement, skill and recipe
  queries; error codes have no indexed content today.
- Evaluate Float16 and Int8 storage only after the Float32 baseline, with
  accuracy and latency comparisons.
- Integrate with the Persistent Goal Engine once its contracts are stable.
