//! Federated discovery over existing resource inventories.
//!
//! Sources publish Level-0 descriptors; the catalog merges them by stable
//! identity with deterministic scope precedence (session > project >
//! ecosystem > global > external). It is a read-only view, not a registry:
//! nothing here owns or mutates the underlying inventories.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use super::{Action, Authorization, ResourceDescriptor, ResourceId, ResourceKind, Scope};

/// One inventory that can enumerate its resources as descriptors.
pub trait DiscoverySource {
    /// Stable name of the inventory, used in provenance and diagnostics.
    fn name(&self) -> &str;
    /// Current descriptors. Must be side-effect free and bounded.
    fn descriptors(&self) -> Vec<ResourceDescriptor>;
}

/// Metadata filter applied before authorization and retrieval.
#[derive(Clone, Debug, Default)]
pub struct DiscoveryFilter {
    /// Restrict to these kinds; empty means every kind.
    pub kinds: BTreeSet<ResourceKind>,
    /// A descriptor must provide at least one of these capabilities.
    pub capabilities: BTreeSet<String>,
    /// A descriptor must carry at least one of these tags.
    pub tags: BTreeSet<String>,
    /// Drop resources an inventory marks unavailable.
    pub available_only: bool,
    /// Restrict to one scope.
    pub scope: Option<Scope>,
}

impl DiscoveryFilter {
    /// A filter that accepts every available or unavailable descriptor.
    #[must_use]
    pub fn all() -> Self {
        Self::default()
    }

    /// Restrict to one kind.
    #[must_use]
    pub fn kind(mut self, kind: ResourceKind) -> Self {
        self.kinds.insert(kind);
        self
    }

    fn matches(&self, descriptor: &ResourceDescriptor) -> bool {
        let Some(kind) = descriptor.id.kind() else {
            return false;
        };
        (self.kinds.is_empty() || self.kinds.contains(&kind))
            && (self.capabilities.is_empty()
                || descriptor
                    .capabilities
                    .iter()
                    .any(|capability| self.capabilities.contains(capability)))
            && (self.tags.is_empty() || descriptor.tags.iter().any(|tag| self.tags.contains(tag)))
            && (!self.available_only || descriptor.availability.is_available())
            && self
                .scope
                .is_none_or(|scope| descriptor.provenance.scope == scope)
    }
}

/// A duplicate identity that a lower-precedence source also supplied.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscoveryConflict {
    pub id: ResourceId,
    pub kept_source: String,
    pub dropped_source: String,
    pub kept_revision: String,
    pub dropped_revision: String,
}

/// Deterministic merged view of every registered discovery source.
#[derive(Clone, Debug, Default)]
pub struct FederatedCatalog {
    entries: BTreeMap<ResourceId, ResourceDescriptor>,
    sources: BTreeMap<ResourceId, String>,
    conflicts: Vec<DiscoveryConflict>,
    revision: u64,
}

impl FederatedCatalog {
    /// An empty catalog.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Merge one source, keeping the highest-precedence descriptor per id.
    ///
    /// Invalid descriptors reject the whole source: a partially indexed
    /// inventory would make authorization decisions on incomplete data.
    pub fn register(&mut self, source: &dyn DiscoverySource) -> Result<usize, super::RoutingError> {
        let mut accepted = 0;
        for descriptor in source.descriptors() {
            descriptor.validate()?;
            let id = descriptor.id.clone();
            let existing = self.entries.get(&id).cloned();
            match existing {
                Some(existing)
                    if existing.provenance.scope.precedence()
                        >= descriptor.provenance.scope.precedence() =>
                {
                    if existing.revision != descriptor.revision {
                        let kept_source = self.sources.get(&id).cloned().unwrap_or_default();
                        self.conflicts.push(DiscoveryConflict {
                            id,
                            kept_source,
                            dropped_source: source.name().to_owned(),
                            kept_revision: existing.revision,
                            dropped_revision: descriptor.revision,
                        });
                    }
                }
                previous => {
                    if let Some(previous) = previous {
                        self.conflicts.push(DiscoveryConflict {
                            id: id.clone(),
                            kept_source: source.name().to_owned(),
                            dropped_source: self.sources.get(&id).cloned().unwrap_or_default(),
                            kept_revision: descriptor.revision.clone(),
                            dropped_revision: previous.revision,
                        });
                    }
                    self.entries.insert(id.clone(), descriptor);
                    self.sources.insert(id, source.name().to_owned());
                    accepted += 1;
                }
            }
        }
        if accepted > 0 {
            self.revision += 1;
        }
        Ok(accepted)
    }

    /// Monotonic revision, bumped whenever the merged view changes.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Content fingerprint of the merged view, for cache keys and evidence.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.revision.to_le_bytes());
        for (id, descriptor) in &self.entries {
            hasher.update(id.as_str().as_bytes());
            hasher.update(b"@");
            hasher.update(descriptor.revision.as_bytes());
            hasher.update(b"|");
        }
        let digest = hasher.finalize();
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// Number of distinct resources.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the catalog is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// One descriptor by identity.
    #[must_use]
    pub fn get(&self, id: &ResourceId) -> Option<&ResourceDescriptor> {
        self.entries.get(id)
    }

    /// Duplicate identities resolved by precedence, in insertion order.
    #[must_use]
    pub fn conflicts(&self) -> &[DiscoveryConflict] {
        &self.conflicts
    }

    /// Metadata matching `filter` that `authorization` permits to discover,
    /// ordered by kind then id.
    #[must_use]
    pub fn discover(
        &self,
        filter: &DiscoveryFilter,
        authorization: &dyn Authorization,
    ) -> Vec<&ResourceDescriptor> {
        self.entries
            .values()
            .filter(|descriptor| filter.matches(descriptor))
            .filter(|descriptor| authorization.authorize(&descriptor.id, Action::Discover))
            .collect()
    }

    /// Ids rejected by authorization for `filter`, for routing reasons.
    #[must_use]
    pub fn denied(
        &self,
        filter: &DiscoveryFilter,
        authorization: &dyn Authorization,
    ) -> Vec<ResourceId> {
        self.entries
            .values()
            .filter(|descriptor| filter.matches(descriptor))
            .filter(|descriptor| !authorization.authorize(&descriptor.id, Action::Discover))
            .map(|descriptor| descriptor.id.clone())
            .collect()
    }

    /// Every descriptor of one kind, ignoring authorization. Use only for
    /// validation or diagnostics; retrieval must go through [`Self::discover`].
    #[must_use]
    pub fn of_kind(&self, kind: ResourceKind) -> Vec<&ResourceDescriptor> {
        self.entries
            .values()
            .filter(|descriptor| descriptor.id.kind() == Some(kind))
            .collect()
    }
}

/// Convenience source over a fixed descriptor list (tests, adapters).
#[derive(Clone, Debug)]
pub struct StaticSource {
    name: String,
    descriptors: Vec<ResourceDescriptor>,
}

impl StaticSource {
    /// Build a source from already-validated descriptors.
    #[must_use]
    pub fn new(name: impl Into<String>, descriptors: Vec<ResourceDescriptor>) -> Self {
        Self {
            name: name.into(),
            descriptors,
        }
    }
}

impl DiscoverySource for StaticSource {
    fn name(&self) -> &str {
        &self.name
    }

    fn descriptors(&self) -> Vec<ResourceDescriptor> {
        self.descriptors.clone()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::{DiscoveryFilter, FederatedCatalog, StaticSource};
    use crate::routing::{
        Action, AllowList, Authorization, Provenance, ResourceDescriptor, ResourceKind, Scope,
    };

    fn descriptor(name: &str, scope: Scope, revision: &str) -> ResourceDescriptor {
        let id = format!("skill:{name}").parse().expect("id");
        let mut descriptor = ResourceDescriptor::new(
            id,
            format!("Skill {name}"),
            Provenance {
                source: format!("{scope:?}"),
                scope,
                revision: revision.to_owned(),
                ..Provenance::default()
            },
        );
        descriptor.revision = revision.to_owned();
        descriptor
    }

    #[test]
    fn higher_scope_wins_duplicate_identity() {
        let mut catalog = FederatedCatalog::new();
        catalog
            .register(&StaticSource::new(
                "global",
                vec![descriptor("tenancy", Scope::Global, "g1")],
            ))
            .expect("registers");
        catalog
            .register(&StaticSource::new(
                "project",
                vec![descriptor("tenancy", Scope::Project, "p1")],
            ))
            .expect("registers");
        let id = "skill:tenancy".parse().expect("id");
        assert_eq!(catalog.len(), 1);
        assert_eq!(catalog.get(&id).expect("entry").revision, "p1");
        assert_eq!(catalog.conflicts().len(), 1);
        assert_eq!(catalog.revision(), 2);
    }

    #[test]
    fn discovery_is_authorized_and_filters_by_kind() {
        let mut catalog = FederatedCatalog::new();
        catalog
            .register(&StaticSource::new(
                "project",
                vec![
                    descriptor("tenancy", Scope::Project, "1"),
                    descriptor("security", Scope::Project, "1"),
                ],
            ))
            .expect("registers");
        let allow = AllowList::new().allow("skill:tenancy");
        let discovered =
            catalog.discover(&DiscoveryFilter::all().kind(ResourceKind::Skill), &allow);
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].id.as_str(), "skill:tenancy");
        assert_eq!(catalog.denied(&DiscoveryFilter::all(), &allow).len(), 1);
        assert!(
            !AllowList::new()
                .allow_for("skill:*", &[Action::Activate])
                .authorize(&"skill:tenancy".parse().expect("id"), Action::Discover)
        );
    }

    #[test]
    fn fingerprint_tracks_content_revision() {
        let mut catalog = FederatedCatalog::new();
        catalog
            .register(&StaticSource::new(
                "project",
                vec![descriptor("tenancy", Scope::Project, "1")],
            ))
            .expect("registers");
        let first = catalog.fingerprint();
        catalog
            .register(&StaticSource::new(
                "session",
                vec![descriptor("tenancy", Scope::Session, "2")],
            ))
            .expect("registers");
        assert_ne!(first, catalog.fingerprint());
    }
}
