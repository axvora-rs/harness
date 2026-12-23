//! Deny-by-default authorization and trust vocabulary for routed resources.
//!
//! Routing never authorizes anything by itself. Every retrieval, activation,
//! and execution decision asks an injected [`Authorization`] implementation.
//! Server-provided metadata (MCP annotations, skill prose) is untrusted and
//! never consulted as permission evidence.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{ResourceId, ResourceKind};

/// What a caller wants to do with a resource.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Read metadata or include it in a candidate index.
    Discover,
    /// Load content (SKILL.md, tool schema) into the task bundle.
    Activate,
    /// Invoke the resource in the executing runtime.
    Execute,
}

impl Action {
    /// Every action, for wildcard grants.
    pub const ALL: [Self; 3] = [Self::Discover, Self::Activate, Self::Execute];
}

/// A fail-closed permission check.
pub trait Authorization {
    /// Whether `resource` may be used for `action`.
    fn authorize(&self, resource: &ResourceId, action: Action) -> bool;
}

/// The default policy: nothing is authorized.
#[derive(Clone, Copy, Debug, Default)]
pub struct DenyAll;

impl Authorization for DenyAll {
    fn authorize(&self, _resource: &ResourceId, _action: Action) -> bool {
        false
    }
}

/// One grant: an exact id or a whole kind, limited to specific actions.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Grant {
    kind: ResourceKind,
    name: Option<String>,
    actions: BTreeSet<Action>,
}

/// Explicit least-privilege allow list.
///
/// Patterns are `kind:name` (exact) or `kind:*` (whole kind). A grant covers
/// the actions requested at build time; `allow` grants all three, while
/// `allow_for` narrows to the listed actions.
#[derive(Clone, Debug, Default)]
pub struct AllowList {
    grants: Vec<Grant>,
}

impl AllowList {
    /// An empty list, which denies everything.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Grant every action on `pattern`.
    #[must_use]
    pub fn allow(self, pattern: &str) -> Self {
        self.allow_for(pattern, &Action::ALL)
    }

    /// Grant only `actions` on `pattern`.
    #[must_use]
    pub fn allow_for(mut self, pattern: &str, actions: &[Action]) -> Self {
        let Some((namespace, name)) = pattern.split_once(':') else {
            return self;
        };
        let Some(kind) = ResourceKind::from_namespace(namespace) else {
            return self;
        };
        let name = (name != "*").then(|| name.to_owned());
        self.grants.push(Grant {
            kind,
            name,
            actions: actions.iter().copied().collect(),
        });
        self
    }

    /// Whether any grant matches at least one of `actions`.
    #[must_use]
    pub fn permits(&self, resource: &ResourceId, actions: &[Action]) -> bool {
        let Some(kind) = resource.kind() else {
            return false;
        };
        self.grants.iter().any(|grant| {
            grant.kind == kind
                && grant
                    .name
                    .as_deref()
                    .is_none_or(|name| name == resource.name())
                && actions.iter().any(|action| grant.actions.contains(action))
        })
    }

    /// Stable digest of the grants, persisted as routing policy evidence.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        let mut material = String::new();
        for grant in &self.grants {
            material.push_str(grant.kind.namespace());
            material.push(':');
            material.push_str(grant.name.as_deref().unwrap_or("*"));
            for action in &grant.actions {
                material.push_str(&format!(",{action:?}"));
            }
            material.push('|');
        }
        crate::store::sha256_hex(material.as_bytes())
    }
}

impl Authorization for AllowList {
    fn authorize(&self, resource: &ResourceId, action: Action) -> bool {
        self.permits(resource, &[action])
    }
}

/// How much a resource's content has been reviewed.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustLevel {
    /// Unreviewed third-party content.
    #[default]
    Untrusted,
    /// Reviewed by a human, not yet approved for automatic activation.
    Reviewed,
    /// Approved for activation under its recorded scope.
    Approved,
}

/// Human approval state of a skill or knowledge artifact.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalState {
    #[default]
    Pending,
    Approved,
    Rejected,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::{Action, AllowList, Authorization, DenyAll};
    use crate::routing::ResourceId;

    #[test]
    fn empty_lists_deny_everything() {
        let id: ResourceId = "skill:tenancy".parse().expect("id");
        assert!(!DenyAll.authorize(&id, Action::Discover));
        assert!(!AllowList::new().authorize(&id, Action::Discover));
    }

    #[test]
    fn kind_wildcards_and_action_narrowing() {
        let skill: ResourceId = "skill:tenancy".parse().expect("id");
        let tool: ResourceId = "mcp_tool:gh/create_issue".parse().expect("id");
        let list = AllowList::new().allow_for("skill:*", &[Action::Discover]);
        assert!(list.authorize(&skill, Action::Discover));
        assert!(!list.authorize(&skill, Action::Activate));
        assert!(!list.authorize(&tool, Action::Discover));
    }
}
