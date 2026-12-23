//! HTTP interface adapter: authenticated, tenant-scoped JSON API.
//!
//! Handlers translate transport concerns into application calls. They never
//! read a tenant from the request body: the tenant always comes from the
//! authenticated subject.

pub mod auth;
pub mod error;
pub mod router;

pub use auth::TokenAuth;
pub use router::{AppState, build_router};
