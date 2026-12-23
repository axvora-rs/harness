use super::router::{Router, search_text};
use super::types::{ReasonCode, RouteOutcome, RouteRequest, RouteStage, RouteStats, reason};
use crate::routing::{
    Action, Bm25, BundleBudget, DiscoveryFilter, ResourceDescriptor, ResourceId, RoutingError,
    TaskCapabilityBundle,
};

impl Router<'_> {
    pub fn resolve(&mut self, request: &RouteRequest) -> Result<RouteOutcome, RoutingError> {
        if request.goal.trim().is_empty() {
            return Err(RoutingError::InvalidRequest("goal is empty".to_owned()));
        }
        let query = request
            .query
            .as_deref()
            .or(request.task.as_deref())
            .unwrap_or(&request.goal);
        let mut bundle = TaskCapabilityBundle::new(request.goal.clone());
        bundle.task = request.task.clone();
        bundle.budget = BundleBudget {
            max_skills: request.max_skills,
            max_tools: request.max_tools,
            max_tokens: request.token_budget,
            estimated_tokens: 0,
        };
        let mut reasons = Vec::new();
        let mut rejected = Vec::new();
        let mut stats = RouteStats::default();
        let mut selected: Vec<ResourceId> = Vec::new();
        let mut stage = RouteStage::Mandatory;
        let mut short_circuited = false;

        if let Some(mandatory) = self.mandatory {
            bundle.mandatory_instructions = mandatory.instructions.clone();
            bundle.mandatory_gates = mandatory.gates.clone();
        }
        reasons.push(reason(
            ReasonCode::MandatoryResolved,
            None,
            format!(
                "{} instructions and {} gates are mandatory",
                bundle.mandatory_instructions.len(),
                bundle.mandatory_gates.len()
            ),
        ));

        stage = stage.max(RouteStage::Discovery);
        let filter = DiscoveryFilter {
            kinds: request.kinds.clone(),
            available_only: true,
            ..DiscoveryFilter::default()
        };
        let discovered: Vec<ResourceDescriptor> = self
            .catalog
            .discover(&filter, self.authorization)
            .into_iter()
            .cloned()
            .collect();
        stats.discovered = discovered.len();
        let denied = self.catalog.denied(&filter, self.authorization);
        stats.denied = denied.len();
        for id in denied {
            rejected.push(reason(
                ReasonCode::Denied,
                Some(id),
                "discovery denied by policy",
            ));
        }

        stage = stage.max(RouteStage::Explicit);
        for id in &request.explicit {
            if self.catalog.get(id).is_none() {
                return Err(RoutingError::InvalidId(format!(
                    "explicit resource {id} was not discovered"
                )));
            }
            if !self.authorization.authorize(id, Action::Activate) {
                return Err(RoutingError::Unauthorized(id.clone()));
            }
            if !selected.contains(id) {
                selected.push(id.clone());
                reasons.push(reason(
                    ReasonCode::ExplicitMatch,
                    Some(id.clone()),
                    "explicitly requested",
                ));
            }
        }
        for descriptor in &discovered {
            if descriptor
                .capabilities
                .iter()
                .any(|capability| request.required_capabilities.contains(capability))
                && !selected.contains(&descriptor.id)
            {
                if self
                    .authorization
                    .authorize(&descriptor.id, Action::Activate)
                {
                    selected.push(descriptor.id.clone());
                    reasons.push(reason(
                        ReasonCode::CapabilityMatch,
                        Some(descriptor.id.clone()),
                        "provides a required capability",
                    ));
                } else {
                    rejected.push(reason(
                        ReasonCode::Denied,
                        Some(descriptor.id.clone()),
                        "activation denied by policy",
                    ));
                }
            }
        }

        stage = stage.max(RouteStage::Rules);
        if let Some(rules) = self.rules {
            for id in rules.select(request, self.catalog, self.authorization) {
                if self.catalog.get(&id).is_some()
                    && self.authorization.authorize(&id, Action::Activate)
                    && !selected.contains(&id)
                {
                    selected.push(id.clone());
                    reasons.push(reason(
                        ReasonCode::RuleMatch,
                        Some(id),
                        "selected by a deterministic rule",
                    ));
                }
            }
        }

        let explicit_complete =
            !request.explicit.is_empty() && request.required_capabilities.is_empty();

        stage = stage.max(RouteStage::Cache);
        if let Some(cache) = self.cache.as_ref() {
            match cache.get(
                &request.fingerprint(),
                self.catalog.revision(),
                self.catalog,
                self.authorization,
            ) {
                Some(cached) => {
                    selected = cached;
                    stats.cache_hit = true;
                    short_circuited = true;
                    reasons.push(reason(
                        ReasonCode::CacheHit,
                        None,
                        "validated cached route reused",
                    ));
                }
                None => reasons.push(reason(
                    ReasonCode::CacheRejected,
                    None,
                    "no valid cached route for this request and catalog revision",
                )),
            }
        }

        let mut tied = false;
        if !short_circuited && !explicit_complete {
            stage = stage.max(RouteStage::Lexical);
            let corpus: Vec<(String, String)> = discovered
                .iter()
                .map(|descriptor| (descriptor.id.to_string(), search_text(descriptor)))
                .collect();
            let index = Bm25::build(corpus);
            let ranked = index.ranked(query);
            stats.lexical_candidates = ranked.len();
            tied = ranked
                .windows(2)
                .any(|pair| pair[0].1 > 0.0 && (pair[0].1 - pair[1].1).abs() < f64::EPSILON);
            let limit = request.max_skills.saturating_add(request.max_tools).max(1);
            for (raw, score) in ranked.into_iter().take(limit) {
                let Ok(id) = raw.parse::<ResourceId>() else {
                    continue;
                };
                if selected.contains(&id) {
                    continue;
                }
                if self.authorization.authorize(&id, Action::Activate) {
                    selected.push(id.clone());
                    reasons.push(reason(
                        ReasonCode::LexicalCandidate,
                        Some(id),
                        format!("lexical score {score:.3}"),
                    ));
                } else {
                    rejected.push(reason(
                        ReasonCode::Denied,
                        Some(id),
                        "activation denied by policy",
                    ));
                }
            }
        }

        let uncovered = request
            .required_capabilities
            .iter()
            .filter(|capability| {
                !selected.iter().any(|id| {
                    self.catalog
                        .get(id)
                        .is_some_and(|descriptor| descriptor.capabilities.contains(*capability))
                })
            })
            .count();
        let ambiguous = tied
            || uncovered > 0
            || selected.len() > request.max_skills.saturating_add(request.max_tools)
            || (request.use_decision_rerank && selected.len() > 1);

        if !short_circuited && ambiguous && request.use_semantic {
            stage = stage.max(RouteStage::Semantic);
            if let Some(semantic) = self.semantic {
                match semantic.retrieve(query, request.max_skills + request.max_tools) {
                    Ok(ids) => {
                        stats.semantic_candidates = ids.len();
                        for id in ids {
                            if self.catalog.get(&id).is_some()
                                && self.authorization.authorize(&id, Action::Activate)
                                && !selected.contains(&id)
                            {
                                selected.push(id.clone());
                                reasons.push(reason(
                                    ReasonCode::SemanticCandidate,
                                    Some(id),
                                    "semantic candidate",
                                ));
                            }
                        }
                    }
                    Err(error) => rejected.push(reason(
                        ReasonCode::AdvisoryFailed,
                        None,
                        format!("semantic stage skipped: {error}"),
                    )),
                }
            }
        }

        if !short_circuited && ambiguous && request.use_decision_rerank && selected.len() > 1 {
            stage = stage.max(RouteStage::Decision);
            if let Some(reranker) = self.reranker {
                let candidates = selected.clone();
                match reranker.rerank(query, &candidates) {
                    Ok(order) => {
                        stats.decision_calls = 1;
                        let mut reordered: Vec<ResourceId> = order
                            .into_iter()
                            .filter(|id| candidates.contains(id))
                            .collect();
                        for id in &candidates {
                            if !reordered.contains(id) {
                                reordered.push(id.clone());
                            }
                        }
                        selected = reordered;
                        reasons.push(reason(
                            ReasonCode::DecisionRerank,
                            None,
                            "advisory rerank reordered eligible candidates only",
                        ));
                    }
                    Err(error) => rejected.push(reason(
                        ReasonCode::AdvisoryFailed,
                        None,
                        format!("decision rerank skipped: {error}"),
                    )),
                }
            }
        }

        let outcome_ids = self.assemble(super::assembly::AssemblyInput {
            request,
            query,
            selected: &selected,
            bundle: &mut bundle,
            reasons: &mut reasons,
            rejected: &mut rejected,
            stage: &mut stage,
            stats: &mut stats,
        })?;
        Ok(RouteOutcome {
            stage,
            short_circuited,
            selected: outcome_ids,
            bundle,
            reasons,
            rejected,
            stats,
        })
    }
}
