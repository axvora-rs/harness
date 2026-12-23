use crate::routing::{
    Authorization, FederatedCatalog, MandatoryPolicy, McpInventory, ResourceDescriptor, RouteCache,
    SkillRecord,
};

use super::types::{DeterministicSelector, Reranker, SemanticRetriever};

/// The pipeline over injected catalogs and policies.
pub struct Router<'a> {
    pub(super) catalog: &'a FederatedCatalog,
    pub(super) authorization: &'a dyn Authorization,
    pub(super) skills: &'a [SkillRecord],
    pub(super) inventory: Option<&'a McpInventory>,
    pub(super) rules: Option<&'a dyn DeterministicSelector>,
    pub(super) semantic: Option<&'a dyn SemanticRetriever>,
    pub(super) reranker: Option<&'a dyn Reranker>,
    pub(super) mandatory: Option<&'a MandatoryPolicy>,
    pub(super) cache: Option<&'a mut RouteCache>,
}

impl<'a> Router<'a> {
    /// A router over one catalog and one authorization policy.
    #[must_use]
    pub fn new(catalog: &'a FederatedCatalog, authorization: &'a dyn Authorization) -> Self {
        Self {
            catalog,
            authorization,
            skills: &[],
            inventory: None,
            rules: None,
            semantic: None,
            reranker: None,
            mandatory: None,
            cache: None,
        }
    }

    #[must_use]
    pub fn with_skills(mut self, skills: &'a [SkillRecord]) -> Self {
        self.skills = skills;
        self
    }

    #[must_use]
    pub fn with_inventory(mut self, inventory: &'a McpInventory) -> Self {
        self.inventory = Some(inventory);
        self
    }

    #[must_use]
    pub fn with_rules(mut self, rules: &'a dyn DeterministicSelector) -> Self {
        self.rules = Some(rules);
        self
    }

    #[must_use]
    pub fn with_semantic(mut self, semantic: &'a dyn SemanticRetriever) -> Self {
        self.semantic = Some(semantic);
        self
    }

    #[must_use]
    pub fn with_reranker(mut self, reranker: &'a dyn Reranker) -> Self {
        self.reranker = Some(reranker);
        self
    }

    #[must_use]
    pub fn with_mandatory(mut self, mandatory: &'a MandatoryPolicy) -> Self {
        self.mandatory = Some(mandatory);
        self
    }

    #[must_use]
    pub fn with_cache(mut self, cache: &'a mut RouteCache) -> Self {
        self.cache = Some(cache);
        self
    }
}

pub(super) fn search_text(descriptor: &ResourceDescriptor) -> String {
    format!(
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
    )
}
