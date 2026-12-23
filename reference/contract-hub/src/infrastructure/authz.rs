//! RBAC adapter over AXVORA authorization.

use axvora_authz::{
    AuthorizationError, AuthorizationRequest, Authorizer, Permission, RbacPolicy, Resource, Role,
    Subject,
};

use crate::application::{AccessControl, AppError};

/// Role-based access control for the reference application.
pub struct RbacAccess {
    policy: RbacPolicy,
}

impl RbacAccess {
    /// A member who may create customers and contracts and read contracts.
    pub fn member() -> Result<Self, AuthorizationError> {
        let mut policy = RbacPolicy::new();
        let role = Role::new("member")
            .grant(Permission::new("customer:create")?)
            .grant(Permission::new("customer:read")?)
            .grant(Permission::new("contract:create")?)
            .grant(Permission::new("contract:read")?)
            .grant(Permission::new("contract:update")?);
        policy.add_role(role);
        Ok(Self { policy })
    }
}

impl AccessControl for RbacAccess {
    fn authorize(
        &self,
        subject: &Subject,
        action: &str,
        resource: &Resource,
    ) -> Result<(), AppError> {
        let request = AuthorizationRequest::new(subject.clone(), action, resource.clone());
        let outcome = self.policy.authorize(&request);
        if outcome.decision.is_allowed() {
            Ok(())
        } else {
            Err(AppError::Unauthorized(outcome.reason))
        }
    }
}
