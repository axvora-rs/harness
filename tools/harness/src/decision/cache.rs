//! Scope-isolated, integrity-checked decision cache.
//!
//! A cache entry is bound to its project scope, decision model, policy
//! revision, request fingerprint, creation time, and response bytes. Entries
//! from another scope or revision never match, stale entries are not reused,
//! and a modified response fails its integrity check. Integrity detection
//! guards against corruption and accidental reuse; it is not a signature and
//! does not authenticate a malicious writer.

use std::{
    collections::BTreeMap,
    time::{SystemTime, UNIX_EPOCH},
};

use sha2::{Digest, Sha256};

use super::{DecisionCache, SystemOneRequest, SystemOneResponse};

/// Default maximum age of a cached decision.
pub const DEFAULT_MAX_AGE_SECS: u64 = 86_400;

/// Identity of one cache entry.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DecisionCacheKey {
    /// Project or tenant scope; entries never cross scopes.
    pub scope: String,
    /// Decision model alias including its revision or tag.
    pub model: String,
    /// Revision of the acceptance policy that produced the entry.
    pub policy_revision: u64,
    /// Hash of the canonical request.
    pub request_fingerprint: String,
}

/// One stored decision with freshness and integrity metadata.
#[derive(Clone, Debug, PartialEq)]
pub struct DecisionCacheRecord {
    pub response: SystemOneResponse,
    pub created_at_unix_secs: u64,
    /// Hash binding the key, creation time, and response bytes.
    pub integrity: String,
}

impl DecisionCacheRecord {
    /// Create a sealed record, or `None` if the response cannot be encoded.
    #[must_use]
    pub fn seal(
        key: &DecisionCacheKey,
        response: SystemOneResponse,
        created_at_unix_secs: u64,
    ) -> Option<Self> {
        let integrity = integrity(key, created_at_unix_secs, &response)?;
        Some(Self {
            response,
            created_at_unix_secs,
            integrity,
        })
    }

    /// Whether the record still matches its key and response bytes.
    #[must_use]
    pub fn verify(&self, key: &DecisionCacheKey) -> bool {
        integrity(key, self.created_at_unix_secs, &self.response)
            .is_some_and(|expected| expected == self.integrity)
    }

    /// Whether the record is usable at `now` with the given maximum age.
    ///
    /// A record from the future is not fresh: clock skew fails closed.
    #[must_use]
    pub fn is_fresh(&self, now_unix_secs: u64, max_age_secs: u64) -> bool {
        now_unix_secs
            .checked_sub(self.created_at_unix_secs)
            .is_some_and(|age| age <= max_age_secs)
    }
}

/// Persistence boundary for sealed records.
pub trait DecisionCacheStore {
    fn load(&self, key: &DecisionCacheKey) -> Option<DecisionCacheRecord>;
    fn store(&mut self, key: DecisionCacheKey, record: DecisionCacheRecord);
}

/// A [`DecisionCache`] that enforces scope, revision, freshness, and integrity.
pub struct VerifiedCache<'a> {
    store: &'a mut dyn DecisionCacheStore,
    scope: String,
    model: String,
    policy_revision: u64,
    now_unix_secs: u64,
    max_age_secs: u64,
}

impl<'a> VerifiedCache<'a> {
    /// Bind a store to one scope, model revision, and policy revision.
    #[must_use]
    pub fn new(
        store: &'a mut dyn DecisionCacheStore,
        scope: impl Into<String>,
        model: impl Into<String>,
        policy_revision: u64,
        now_unix_secs: u64,
    ) -> Self {
        Self {
            store,
            scope: scope.into(),
            model: model.into(),
            policy_revision,
            now_unix_secs,
            max_age_secs: DEFAULT_MAX_AGE_SECS,
        }
    }

    /// Override the maximum age; zero disables reuse after creation.
    #[must_use]
    pub fn with_max_age_secs(mut self, max_age_secs: u64) -> Self {
        self.max_age_secs = max_age_secs;
        self
    }

    fn key(&self, request: &SystemOneRequest) -> Option<DecisionCacheKey> {
        let bytes = serde_json::to_vec(request).ok()?;
        Some(DecisionCacheKey {
            scope: self.scope.clone(),
            model: self.model.clone(),
            policy_revision: self.policy_revision,
            request_fingerprint: hex(&Sha256::digest(bytes)),
        })
    }
}

impl DecisionCache for VerifiedCache<'_> {
    fn get(&self, request: &SystemOneRequest) -> Option<SystemOneResponse> {
        let key = self.key(request)?;
        let record = self.store.load(&key)?;
        (record.verify(&key) && record.is_fresh(self.now_unix_secs, self.max_age_secs))
            .then_some(record.response)
    }

    fn put(&mut self, request: &SystemOneRequest, response: &SystemOneResponse) {
        let Some(key) = self.key(request) else {
            return;
        };
        if let Some(record) = DecisionCacheRecord::seal(&key, response.clone(), self.now_unix_secs)
        {
            self.store.store(key, record);
        }
    }
}

/// Current wall-clock second, saturating at zero before the Unix epoch.
#[must_use]
pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

fn integrity(
    key: &DecisionCacheKey,
    created_at_unix_secs: u64,
    response: &SystemOneResponse,
) -> Option<String> {
    let response = serde_json::to_vec(response).ok()?;
    let mut hasher = Sha256::new();
    for field in [
        key.scope.as_bytes(),
        key.model.as_bytes(),
        key.request_fingerprint.as_bytes(),
    ] {
        hasher.update(field);
        hasher.update([0]);
    }
    hasher.update(key.policy_revision.to_le_bytes());
    hasher.update(created_at_unix_secs.to_le_bytes());
    hasher.update(response);
    Some(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// In-memory store for tests and bounded local runs.
#[derive(Default)]
pub struct MemoryCacheStore {
    entries: BTreeMap<DecisionCacheKey, DecisionCacheRecord>,
}

impl MemoryCacheStore {
    /// Number of stored entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no entry is stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl DecisionCacheStore for MemoryCacheStore {
    fn load(&self, key: &DecisionCacheKey) -> Option<DecisionCacheRecord> {
        self.entries.get(key).cloned()
    }

    fn store(&mut self, key: DecisionCacheKey, record: DecisionCacheRecord) {
        self.entries.insert(key, record);
    }
}
