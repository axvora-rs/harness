//! Bearer-token authentication.
//!
//! Tokens are configuration, never hardcoded: `token:tenant:role` entries are
//! supplied by the host. A token resolves to a [`Subject`]; the tenant and role
//! it carries are the only source of request identity.

use std::collections::BTreeMap;

use axum::extract::FromRequestParts;
use axum::http::{StatusCode, header, request::Parts};
use axvora_api::Problem;
use axvora_authz::Subject;
use axvora_tenancy::TenantId;

use super::error::ApiError;
use super::router::AppState;

/// Static token table for the reference deployment.
#[derive(Clone, Debug, Default)]
pub struct TokenAuth {
    tokens: BTreeMap<String, Subject>,
}

impl TokenAuth {
    /// Build from `(token, subject)` pairs.
    pub fn new(entries: impl IntoIterator<Item = (String, Subject)>) -> Self {
        Self {
            tokens: entries.into_iter().collect(),
        }
    }

    /// Parse `token:tenant:role[,token:tenant:role...]`.
    ///
    /// Empty tokens, tenants, or roles are rejected instead of defaulted.
    pub fn from_spec(spec: &str) -> Result<Self, String> {
        let mut tokens = BTreeMap::new();
        for entry in spec
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
        {
            let mut parts = entry.splitn(3, ':');
            let token = parts.next().unwrap_or_default().trim();
            let tenant = parts.next().unwrap_or_default().trim();
            let role = parts.next().unwrap_or_default().trim();
            if token.is_empty() || tenant.is_empty() || role.is_empty() {
                return Err(format!(
                    "invalid token entry `{entry}`: expected `token:tenant:role`"
                ));
            }
            TenantId::new(tenant)
                .map_err(|error| format!("invalid tenant `{tenant}` in token entry: {error}"))?;
            tokens.insert(
                token.to_owned(),
                Subject::new(format!("client-{tenant}"))
                    .with_tenant(tenant)
                    .with_role(role),
            );
        }
        if tokens.is_empty() {
            return Err("at least one `token:tenant:role` entry is required".to_owned());
        }
        Ok(Self { tokens })
    }

    /// Resolve a bearer token. Unknown tokens are `None`, never a default.
    pub fn subject(&self, token: &str) -> Option<&Subject> {
        self.tokens.get(token)
    }
}

/// The authenticated caller of a request.
pub struct Principal(pub Subject);

impl FromRequestParts<AppState> for Principal {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .ok_or_else(|| {
                ApiError::new(
                    Problem::from_status(StatusCode::UNAUTHORIZED)
                        .with_detail("missing bearer token"),
                )
            })?;
        state
            .auth()
            .subject(token)
            .cloned()
            .map(Principal)
            .ok_or_else(|| {
                ApiError::new(
                    Problem::from_status(StatusCode::UNAUTHORIZED)
                        .with_detail("invalid bearer token"),
                )
            })
    }
}
