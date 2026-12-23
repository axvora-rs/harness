//! Standards-compatible skill discovery, applicability, and progressive
//! activation.
//!
//! A [`SkillRecord`] is Level-0 metadata. Resolution decides *which* skills
//! apply and in what order; loading the SKILL.md body is a separate,
//! on-demand step performed by the caller only for `activated` ids. Skill
//! instructions stay untrusted until approval and trust checks pass.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    Action, ApprovalState, Authorization, Bm25, ResourceDescriptor, ResourceId, TrustLevel,
};
use crate::capability::Version;
use crate::context::SkillMetadata;

mod skills_deps;
mod skills_types;

use skills_deps::dependency_closure;
pub use skills_types::*;

/// One skill's metadata plus the fields routing needs beyond a descriptor.
#[derive(Clone, Debug)]
pub struct SkillRecord {
    pub descriptor: ResourceDescriptor,
    /// Repository-relative SKILL.md path, loaded only on activation.
    pub path: String,
    pub approval: ApprovalState,
    pub trust: TrustLevel,
    pub since: Option<Version>,
    pub until: Option<Version>,
    /// A declared version bound failed to parse; the skill never applies.
    pub version_bound_invalid: bool,
    /// Other skills (or required external resources) this skill needs.
    pub dependencies: BTreeSet<ResourceId>,
    /// MCP tool ids that must be available before activation.
    pub required_tools: BTreeSet<String>,
    /// Verified effectiveness in `0.0..=1.0`, when measured.
    pub effectiveness: Option<f64>,
    /// Baseline skills are offered even without a tag match.
    pub baseline: bool,
}

impl SkillRecord {
    /// Adapt the existing context-engine skill metadata without re-parsing it.
    pub fn from_metadata(
        metadata: &SkillMetadata,
        scope: super::Scope,
        approval: ApprovalState,
        trust: TrustLevel,
    ) -> Result<Self, super::RoutingError> {
        let id = ResourceId::new(super::ResourceKind::Skill, &metadata.id)?;
        let since_raw = metadata.since.as_deref();
        let until_raw = metadata.until.as_deref();
        let since = since_raw.and_then(Version::parse);
        let until = until_raw.and_then(Version::parse);
        let version_bound_invalid =
            (since_raw.is_some() && since.is_none()) || (until_raw.is_some() && until.is_none());
        let mut descriptor = ResourceDescriptor::new(
            id,
            metadata.title.clone(),
            super::Provenance {
                source: metadata.path.clone(),
                scope,
                ..super::Provenance::default()
            },
        )
        .with_summary(metadata.description.clone())
        .with_capabilities(metadata.capabilities.iter().cloned());
        descriptor.tags = metadata.activation_tags.iter().cloned().collect();
        descriptor.version = since_raw.map(str::to_owned);
        Ok(Self {
            descriptor,
            path: metadata.path.clone(),
            approval,
            trust,
            since,
            until,
            version_bound_invalid,
            dependencies: BTreeSet::new(),
            required_tools: BTreeSet::new(),
            effectiveness: None,
            baseline: metadata.id == "axvora-engineering-standards",
        })
    }

    fn applies_at(&self, version: Option<Version>) -> bool {
        if self.version_bound_invalid {
            return false;
        }
        let Some(version) = version else {
            return true;
        };
        if self.since.is_some_and(|since| version < since) {
            return false;
        }
        if self.until.is_some_and(|until| version >= until) {
            return false;
        }
        true
    }
}

/// Resolve applicable skills under authorization, approval, dependency, and
/// budget constraints. Never reads SKILL.md content.
#[must_use]
pub fn resolve_skills(
    records: &[SkillRecord],
    catalog: &super::FederatedCatalog,
    request: &SkillSelectionRequest<'_>,
    authorization: &dyn Authorization,
) -> SkillSelection {
    let by_id: BTreeMap<ResourceId, &SkillRecord> = records
        .iter()
        .map(|record| (record.descriptor.id.clone(), record))
        .collect();

    let mut eligible: Vec<(&SkillRecord, i64, SkillReasonCode)> = Vec::new();
    let mut rejected = Vec::new();
    let mut reasons = Vec::new();

    let corpus: Vec<(String, String)> = records
        .iter()
        .filter(|record| catalog.get(&record.descriptor.id).is_some())
        .map(|record| {
            let descriptor = &record.descriptor;
            let text = format!(
                "{} {} {} {}",
                descriptor.title,
                descriptor.summary,
                descriptor
                    .capabilities
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" "),
                descriptor
                    .tags
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" "),
            );
            (descriptor.id.to_string(), text)
        })
        .collect();
    let lexical = Bm25::build(corpus);
    let lexical_scores = lexical.scores(request.task);

    for record in records {
        let id = &record.descriptor.id;
        let reject = |code, detail: &str| SkillRejection {
            id: id.clone(),
            code,
            detail: detail.to_owned(),
        };
        if catalog.get(id).is_none() {
            rejected.push(reject(
                SkillRejectCode::Unavailable,
                "not in the federated catalog",
            ));
            continue;
        }
        if !authorization.authorize(id, Action::Activate) {
            rejected.push(reject(
                SkillRejectCode::Unauthorized,
                "activation denied by policy",
            ));
            continue;
        }
        if !record.descriptor.availability.is_available() {
            rejected.push(reject(
                SkillRejectCode::Unavailable,
                "inventory marks it unavailable",
            ));
            continue;
        }
        if record.approval != ApprovalState::Approved {
            let code = if record.approval == ApprovalState::Rejected {
                SkillRejectCode::ApprovalRejected
            } else {
                SkillRejectCode::ApprovalPending
            };
            rejected.push(reject(code, "skill is not approved for activation"));
            continue;
        }
        if record.trust < TrustLevel::Reviewed {
            rejected.push(reject(
                SkillRejectCode::Untrusted,
                "skill content is unreviewed",
            ));
            continue;
        }
        if !record.applies_at(request.version) {
            rejected.push(reject(
                SkillRejectCode::VersionOutOfRange,
                "skill does not apply to the target AXVORA version",
            ));
            continue;
        }
        if !record.required_tools.is_subset(request.available_tools) {
            rejected.push(reject(
                SkillRejectCode::MissingTool,
                "required MCP tool is not available",
            ));
            continue;
        }

        let explicit = request.explicit.contains(id);
        let capability_hits = record
            .descriptor
            .capabilities
            .intersection(request.capabilities)
            .count();
        let lexical_score = lexical_scores.get(id.as_str()).copied().unwrap_or(0.0);
        let mut score = 0i64;
        let mut code = None;
        if explicit {
            score += 1_000;
            code = Some(SkillReasonCode::Explicit);
        }
        if capability_hits > 0 {
            score += (capability_hits as i64) * 10;
            if code.is_none() {
                code = Some(SkillReasonCode::CapabilityMatch);
            }
        }
        if lexical_score > 0.0 {
            score += (lexical_score.min(100.0) as i64).max(1);
            if code.is_none() {
                code = Some(SkillReasonCode::LexicalMatch);
            }
        }
        if record.baseline {
            score += 1;
            if code.is_none() {
                code = Some(SkillReasonCode::Baseline);
            }
        }
        if let Some(code) = code {
            eligible.push((record, score, code));
        } else {
            rejected.push(reject(
                SkillRejectCode::NotMatched,
                "no task, tag, or capability match",
            ));
        }
    }

    eligible.sort_by(|left, right| {
        right
            .1
            .cmp(&left.1)
            .then_with(|| {
                let left_effectiveness = left.0.effectiveness.unwrap_or(0.0);
                let right_effectiveness = right.0.effectiveness.unwrap_or(0.0);
                right_effectiveness.total_cmp(&left_effectiveness)
            })
            .then_with(|| left.0.descriptor.id.cmp(&right.0.descriptor.id))
    });

    let mut activated = Vec::new();
    let mut activated_set = BTreeSet::new();
    let mut selected = Vec::new();
    let mut tokens = 0usize;
    for (record, _, code) in eligible {
        if selected.len() >= request.max_active {
            rejected.push(SkillRejection {
                id: record.descriptor.id.clone(),
                code: SkillRejectCode::BudgetExceeded,
                detail: "maximum active skills reached".to_owned(),
            });
            continue;
        }
        match dependency_closure(
            record,
            &by_id,
            catalog,
            request,
            authorization,
            &activated_set,
        ) {
            Ok(closure) => {
                let added: usize = closure
                    .iter()
                    .filter(|id| !activated_set.contains(*id))
                    .filter_map(|id| by_id.get(id))
                    .map(|record| record.descriptor.cost_tokens)
                    .sum();
                if tokens + added > request.token_budget {
                    rejected.push(SkillRejection {
                        id: record.descriptor.id.clone(),
                        code: SkillRejectCode::BudgetExceeded,
                        detail: format!("token budget {} exceeded", request.token_budget),
                    });
                    continue;
                }
                tokens += added;
                for id in closure {
                    if activated_set.insert(id.clone()) {
                        activated.push(id);
                    }
                }
                selected.push(record.descriptor.id.clone());
                reasons.push(SkillReason {
                    id: record.descriptor.id.clone(),
                    code,
                    detail: match code {
                        SkillReasonCode::Explicit => "explicitly requested",
                        SkillReasonCode::CapabilityMatch => "provides a required capability",
                        SkillReasonCode::LexicalMatch => "matches the task text",
                        SkillReasonCode::Baseline => "baseline engineering standard",
                        SkillReasonCode::Dependency => "required by a selected skill",
                    }
                    .to_owned(),
                });
            }
            Err((dep_code, detail)) => rejected.push(SkillRejection {
                id: record.descriptor.id.clone(),
                code: dep_code,
                detail,
            }),
        }
    }

    let load_paths = activated
        .iter()
        .filter_map(|id| {
            by_id
                .get(id)
                .map(|record| (id.clone(), record.path.clone()))
        })
        .collect();

    SkillSelection {
        selected,
        activated,
        rejected,
        reasons,
        tokens,
        load_paths,
    }
}

/// Map a reviewed skill-lock review status to routing approval and trust.
///
/// Only reviewed local content is approvable; anything unrecognized stays
/// pending and untrusted (fail closed).
#[must_use]
pub fn review_state(review: &str) -> (ApprovalState, TrustLevel) {
    match review {
        "local-repository" | "reviewed" | "approved" => {
            (ApprovalState::Approved, TrustLevel::Reviewed)
        }
        _ => (ApprovalState::Pending, TrustLevel::Untrusted),
    }
}

/// Adapt the reviewed skill-lock inventory into routing records.
///
/// Skills absent from the lock are not records: an uninventoried skill is not
/// discoverable, let alone activatable.
pub fn records_from_lock(
    catalog: &crate::context::SkillCatalog,
    lock: &crate::model::SkillLock,
    scope: super::Scope,
) -> Result<Vec<SkillRecord>, super::RoutingError> {
    let mut records = Vec::new();
    for metadata in catalog.skills.values() {
        let Some(entry) = lock.skills.iter().find(|entry| entry.name == metadata.id) else {
            continue;
        };
        let (approval, trust) = review_state(&entry.review);
        let mut record = SkillRecord::from_metadata(metadata, scope, approval, trust)?;
        for dependency in &entry.dependencies {
            record.dependencies.insert(dependency.parse()?);
        }
        record.required_tools = entry.required_tools.iter().cloned().collect();
        records.push(record);
    }
    Ok(records)
}

#[cfg(test)]
#[path = "skills_tests.rs"]
mod tests;
