# Hybrid Retrieval & Reciprocal Rank Fusion

AXVORA's context retrieval engine avoids single-index failure modes by blending four complementary search dimensions.

## 1. Retrieval Dimensions

1. **Exact & Semantic Code Symbol Search**: Queries the Rust semantic index (`.harness/context/index/semantic_index.json`) for crates, structs, enums, traits, functions, methods, and line ranges.
2. **BM25 Documentation Search**: Queries the section-level Markdown inverted index (`.harness/context/index/doc_index.json`) over architecture guides, ADRs, and security policies.
3. **Graphify Knowledge Graph Proximity**: Traverses Graphify node labels, degrees, and architectural community hubs.
4. **Git Working Tree Relevance**: Applies a dynamic relevance boost (+0.05) to symbols and documents located in dirty/modified files relative to Git HEAD.

## 2. Reciprocal Rank Fusion (RRF)

Results across dimensions are merged using Reciprocal Rank Fusion:

$$\text{RRF Score}(d) = \sum_{m \in M} \frac{w_m}{k + \text{rank}_m(d)}$$

Where:
- $k = 60.0$ (standard smoothing constant)
- $w_{\text{code}} = 1.0$
- $w_{\text{doc}} = 1.0$
- $w_{\text{graph}} = 0.85$
- $\text{boost}_{\text{git}} = +0.05$

RRF ensures that items appearing near the top of multiple indexes (or matching both a code signature and an ADR) rank highest.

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
