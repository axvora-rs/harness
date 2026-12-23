//! Short-circuiting adaptive routing pipeline.
//!
//! Stages run in order and each may short-circuit the rest when it already
//! produced a complete, authorized selection: mandatory requirements,
//! discovery, authorization, explicit identifiers and capabilities,
//! deterministic rules, validated cache reuse, lexical retrieval, optional
//! semantic retrieval, optional advisory Decision Model reranking, dependency
//! resolution, validation, and bundle assembly.
//!
//! Inference is never invoked when deterministic matching suffices, and an
//! optional stage failure degrades to the deterministic result instead of
//! failing the route.
//!
//! Layout: `types` holds the request, outcome, reason, and stage vocabulary;
//! `cache` the validated route cache; `router` the injected dependencies;
//! `resolve` the retrieval stages; `assembly` dependency resolution, MCP tool
//! exposure, validation, and bundle finalization.

mod assembly;
mod cache;
mod resolve;
mod router;
mod types;

pub use cache::RouteCache;
pub use router::Router;
pub use types::{
    DeterministicSelector, MandatoryPolicy, NoReranker, NoRules, NoSemanticRetriever, ReasonCode,
    Reranker, RouteOutcome, RouteReason, RouteRequest, RouteStage, RouteStats, SemanticRetriever,
};
