use std::collections::BTreeMap;

use crate::routing::{Action, Authorization, FederatedCatalog, ResourceId};

#[derive(Clone, Debug)]
struct CachedRoute {
    catalog_revision: u64,
    selected: Vec<ResourceId>,
    revisions: BTreeMap<ResourceId, String>,
}

/// Bounded validated route cache. A hit is reused only after every selected
/// resource is revalidated against the current catalog, revision, and policy.
#[derive(Clone, Debug, Default)]
pub struct RouteCache {
    entries: BTreeMap<String, CachedRoute>,
    capacity: usize,
}

impl RouteCache {
    /// A cache bounded to `capacity` entries (oldest insertion evicted).
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            entries: BTreeMap::new(),
            capacity,
        }
    }

    /// Number of entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the cache is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn get(
        &self,
        key: &str,
        catalog_revision: u64,
        catalog: &FederatedCatalog,
        authorization: &dyn Authorization,
    ) -> Option<Vec<ResourceId>> {
        let entry = self.entries.get(key)?;
        if entry.catalog_revision != catalog_revision {
            return None;
        }
        for id in &entry.selected {
            let descriptor = catalog.get(id)?;
            if !authorization.authorize(id, Action::Activate) {
                return None;
            }
            if entry.revisions.get(id) != Some(&descriptor.revision) {
                return None;
            }
        }
        Some(entry.selected.clone())
    }

    pub(super) fn put(
        &mut self,
        key: String,
        catalog_revision: u64,
        selected: Vec<ResourceId>,
        revisions: BTreeMap<ResourceId, String>,
    ) {
        if self.capacity == 0 {
            return;
        }
        if self.entries.len() >= self.capacity
            && !self.entries.contains_key(&key)
            && let Some(oldest) = self.entries.keys().next().cloned()
        {
            self.entries.remove(&oldest);
        }
        self.entries.insert(
            key,
            CachedRoute {
                catalog_revision,
                selected,
                revisions,
            },
        );
    }
}
