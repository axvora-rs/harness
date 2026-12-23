//! Rank fusion for hybrid retrieval.
//!
//! Reciprocal-rank fusion uses only each retriever's ordering, so unbounded
//! BM25 sums and bounded cosine similarities never need calibration against
//! each other. It is deterministic: equal fused scores are ordered by id.

/// Fuse ranked id lists into one deterministic ranking.
///
/// Uses the same reciprocal-rank contribution as context retrieval, so both
/// layers fuse rankings with identical semantics.
#[must_use]
pub fn reciprocal_rank_fusion(rankings: &[Vec<String>]) -> Vec<(String, f64)> {
    let mut fused: std::collections::BTreeMap<String, f64> = std::collections::BTreeMap::new();
    for ranking in rankings {
        for (position, id) in ranking.iter().enumerate() {
            *fused.entry(id.clone()).or_insert(0.0) +=
                crate::context::retrieval::score(position, 1.0);
        }
    }
    let mut fused: Vec<(String, f64)> = fused.into_iter().collect();
    fused.sort_by(|left, right| {
        right
            .1
            .total_cmp(&left.1)
            .then_with(|| left.0.cmp(&right.0))
    });
    fused
}

#[cfg(test)]
mod tests {
    use super::reciprocal_rank_fusion;

    #[test]
    fn agreement_between_retrievers_wins() {
        let fused = reciprocal_rank_fusion(&[
            vec!["a".to_owned(), "b".to_owned()],
            vec!["b".to_owned(), "c".to_owned()],
        ]);
        assert_eq!(fused[0].0, "b");
        assert_eq!(fused.len(), 3);
    }

    #[test]
    fn ties_break_by_id() {
        let fused = reciprocal_rank_fusion(&[vec!["z".to_owned()], vec!["a".to_owned()]]);
        assert_eq!(fused[0].0, "a");
        assert_eq!(fused[1].0, "z");
    }
}
