//! Deterministic-first resolution of decision requests.
//!
//! Resolution order: deterministic rules, a previously validated cached
//! answer, the authorized decision model, escalation, then abstention.
//! Every stage is injected, so this module owns no provider, storage, or
//! authorization. A resolution is advisory: it never grants permission and
//! never bypasses authorization, budget, ownership, evidence, or quality
//! gates.

use std::collections::BTreeMap;

use super::{
    DecisionClient, DecisionDisposition, DecisionError, DecisionOutcome, DecisionPolicy,
    SystemOneRequest, SystemOneResponse, UncertaintyReason,
};

/// Deterministic rules evaluated before any model call.
pub trait DeterministicRules {
    /// Return answers for the request, `None` to continue, or an error.
    fn decide(
        &self,
        request: &SystemOneRequest,
    ) -> Result<Option<SystemOneResponse>, DecisionError>;
}

/// Storage for validated decisions.
///
/// Implementations must treat stored values as untrusted: the router
/// revalidates every entry against its request before reuse.
pub trait DecisionCache {
    fn get(&self, request: &SystemOneRequest) -> Option<SystemOneResponse>;
    fn put(&mut self, request: &SystemOneRequest, response: &SystemOneResponse);
}

/// A decision model behind the provider-neutral client boundary.
pub trait DecisionSource {
    fn decide(&self, request: &SystemOneRequest) -> Result<SystemOneResponse, DecisionError>;
}

impl DecisionSource for DecisionClient {
    fn decide(&self, request: &SystemOneRequest) -> Result<SystemOneResponse, DecisionError> {
        DecisionClient::decide(self, request)
    }
}

/// Which stage resolved a request, or why none did.
#[derive(Clone, Debug, PartialEq)]
pub enum DecisionResolution {
    /// Deterministic rules produced the answers; no model was called.
    Deterministic(SystemOneResponse),
    /// A previously stored answer was revalidated and reused.
    Cached(SystemOneResponse),
    /// The decision model produced the answers and they cleared policy.
    Model(SystemOneResponse),
    /// The answer was uncertain; an authorized reasoning agent or human is next.
    Escalated { reason: UncertaintyReason },
    /// No answer was accepted; the caller continues without a decision.
    Abstained { reason: UncertaintyReason },
    /// A stage failed; no fallback was attempted.
    Failed(DecisionError),
}

/// Per-question policy outcomes for a resolved request.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedDecision {
    pub resolution: DecisionResolution,
    pub outcomes: BTreeMap<String, DecisionOutcome>,
}

/// Applies the resolution order to one request at a time.
pub struct DecisionRouter<'a> {
    source: &'a dyn DecisionSource,
    rules: Option<&'a dyn DeterministicRules>,
    cache: Option<&'a mut dyn DecisionCache>,
    policy: DecisionPolicy,
}

impl<'a> DecisionRouter<'a> {
    /// Build a router with the mandatory model source and policy.
    #[must_use]
    pub fn new(source: &'a dyn DecisionSource, policy: DecisionPolicy) -> Self {
        Self {
            source,
            rules: None,
            cache: None,
            policy,
        }
    }

    /// Prefer deterministic rules when they apply.
    #[must_use]
    pub fn with_rules(mut self, rules: &'a dyn DeterministicRules) -> Self {
        self.rules = Some(rules);
        self
    }

    /// Reuse and store validated answers through the given cache.
    #[must_use]
    pub fn with_cache(mut self, cache: &'a mut dyn DecisionCache) -> Self {
        self.cache = Some(cache);
        self
    }

    /// Resolve one request without making a model call when an earlier stage
    /// suffices.
    pub fn resolve(&mut self, request: &SystemOneRequest) -> ResolvedDecision {
        if let Err(error) = request.validate() {
            return failed(error);
        }

        if let Some(rules) = self.rules {
            match rules.decide(request) {
                Ok(Some(response)) => {
                    if response.validate_against(request).is_err() {
                        return failed(DecisionError::InvalidResponse);
                    }
                    return ResolvedDecision {
                        resolution: DecisionResolution::Deterministic(response),
                        outcomes: BTreeMap::new(),
                    };
                }
                Ok(None) => {}
                Err(error) => return failed(error),
            }
        }

        // A cached entry is reused only after revalidation; a poisoned entry is
        // ignored, never trusted.
        if let Some(cache) = self.cache.as_mut()
            && let Some(cached) = cache.get(request)
            && cached.validate_against(request).is_ok()
        {
            return ResolvedDecision {
                resolution: DecisionResolution::Cached(cached),
                outcomes: BTreeMap::new(),
            };
        }

        let response = match self.source.decide(request) {
            Ok(response) => response,
            Err(error) => return failed(error),
        };
        let outcomes = match self.policy.assess(request, &response) {
            Ok(outcomes) => outcomes,
            Err(error) => return failed(error),
        };

        let resolution = match self.policy.disposition(&outcomes) {
            DecisionDisposition::Decided => {
                if let Some(cache) = self.cache.as_mut() {
                    cache.put(request, &response);
                }
                DecisionResolution::Model(response)
            }
            DecisionDisposition::Escalated(reason) => DecisionResolution::Escalated { reason },
            DecisionDisposition::Abstained(reason) => DecisionResolution::Abstained { reason },
        };
        ResolvedDecision {
            resolution,
            outcomes,
        }
    }
}

fn failed(error: DecisionError) -> ResolvedDecision {
    ResolvedDecision {
        resolution: DecisionResolution::Failed(error),
        outcomes: BTreeMap::new(),
    }
}
