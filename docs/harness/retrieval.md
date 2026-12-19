# Hybrid Retrieval & Reciprocal Rank Fusion

AXVORA's context retrieval engine avoids single-index failure modes by blending four complementary search dimensions.

## 1. Retrieval Dimensions

1. **Exact & Semantic Code Symbol Search**: Queries the Rust semantic index (`.harness/context/index/semantic_index.json`) for crates, structs, enums, traits, functions, methods, and line ranges.
2. **BM25 Documentation Search**: Queries the section-level Markdown inverted index (`.harness/context/index/doc_index.json`) over architecture guides, ADRs, and security policies.
3. **Graphify Knowledge Graph Search**: Searches Graphify node IDs and labels.
4. **Git Working Tree Relevance**: Applies one +0.005 boost to results whose file path exactly matches a dirty file.

## 2. Reciprocal Rank Fusion (RRF)

Results across dimensions are merged using Reciprocal Rank Fusion:

$$\text{RRF Score}(d) = \sum_{m \in M} \frac{w_m}{k + \text{rank}_m(d)}$$

Where:
- $k = 60.0$ (standard smoothing constant)
- $w_{\text{code}} = 1.0$
- $w_{\text{doc}} = 1.0$
- $w_{\text{graph}} = 0.85$
- $\text{boost}_{\text{git}} = +0.005$

Graph hits contribute to a code symbol or document section when the file and
label match, the graph type matches, and the pair is unique in both indexes.
For code nodes only, Graphify's ASCII function and method labels match
callable symbols with the corresponding name. Ambiguous names, different files, and concepts
remain separate. Graph source locations are not currently retained by the
public graph model, so matching does not verify line numbers.
Repeated names in one file are distinguished by line number. The dirty file
boost is applied once per result and does not use substring matching. Git
status uses NUL-delimited paths, including both sides of renames.

The identity rule follows the approach used in
[Graphify's graph merge](https://github.com/Graphify-Labs/graphify/blob/27692ddcecec0e183315329e8f418a7c1ff62244/graphify/build.py#L99-L126).
The existing rank formula was compared with
[Qdrant's RRF implementation](https://github.com/qdrant/qdrant/blob/f3b7a4fba9f7876d436d11018c106e1f2f14e926/lib/segment/src/common/reciprocal_rank_fusion.rs#L1-L78).
Qdrant aggregates shared IDs and uses a different weighting formula; AXVORA
retains its existing weights and resolves identities at the index boundary.

## 3. Scoped CLI Query Usage

```sh
just context-query "<query>"
```

Example:
```sh
just context-query "envelope encryption"
```

Returns ranked results with:
- Exact RRF score
- Entity title and category (`code_struct`, `documentation`, `graph_concept`)
- File path and 1-based line ranges
- Excerpt snippet
