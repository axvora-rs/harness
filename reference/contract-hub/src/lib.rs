//! AXVORA reference application: tenant-scoped customer and contract management.
//!
//! Layers are explicit: `domain` holds business rules and invariants,
//! `application` holds use cases and ports, and `infrastructure` holds
//! adapters for persistence, events, authorization, notifications, and health.

pub mod application;
pub mod domain;
pub mod http;
pub mod infrastructure;
