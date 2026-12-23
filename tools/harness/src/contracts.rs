//! Versioned, provider-neutral contracts shared by runtime integrations.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// Version of the serialized extension capability manifest.
pub const EXTENSION_CONTRACT_VERSION: u16 = 1;

/// Capabilities an adapter can advertise without claiming provider identity.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Streaming,
    StructuredOutput,
    ToolCalling,
    Cancellation,
    Embeddings,
    MultimodalInput,
    RemoteExecution,
    FilesystemAccess,
    NetworkAccess,
    Checkpointing,
    SessionCreation,
    SessionRecovery,
    SessionFork,
    IsolatedWorkspace,
    StructuredEvents,
    AgentProfiles,
    ExplicitModelSelection,
}

impl Capability {
    /// Stable wire name (`snake_case`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Streaming => "streaming",
            Self::StructuredOutput => "structured_output",
            Self::ToolCalling => "tool_calling",
            Self::Cancellation => "cancellation",
            Self::Embeddings => "embeddings",
            Self::MultimodalInput => "multimodal_input",
            Self::RemoteExecution => "remote_execution",
            Self::FilesystemAccess => "filesystem_access",
            Self::NetworkAccess => "network_access",
            Self::Checkpointing => "checkpointing",
            Self::SessionCreation => "session_creation",
            Self::SessionRecovery => "session_recovery",
            Self::SessionFork => "session_fork",
            Self::IsolatedWorkspace => "isolated_workspace",
            Self::StructuredEvents => "structured_events",
            Self::AgentProfiles => "agent_profiles",
            Self::ExplicitModelSelection => "explicit_model_selection",
        }
    }

    /// Parse a stable wire name. Unknown names are rejected, never defaulted.
    pub fn parse(value: &str) -> Option<Self> {
        [
            Self::Streaming,
            Self::StructuredOutput,
            Self::ToolCalling,
            Self::Cancellation,
            Self::Embeddings,
            Self::MultimodalInput,
            Self::RemoteExecution,
            Self::FilesystemAccess,
            Self::NetworkAccess,
            Self::Checkpointing,
            Self::SessionCreation,
            Self::SessionRecovery,
            Self::SessionFork,
            Self::IsolatedWorkspace,
            Self::StructuredEvents,
            Self::AgentProfiles,
            Self::ExplicitModelSelection,
        ]
        .into_iter()
        .find(|capability| capability.as_str() == value)
    }
}

impl std::str::FromStr for Capability {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value).ok_or_else(|| format!("unknown capability '{value}'"))
    }
}

/// Machine-readable capability declaration exchanged at an extension boundary.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CapabilityManifest {
    pub contract_version: u16,
    pub capabilities: BTreeSet<Capability>,
}

impl CapabilityManifest {
    /// Create a manifest using the current extension contract version.
    pub fn new(capabilities: impl IntoIterator<Item = Capability>) -> Self {
        Self {
            contract_version: EXTENSION_CONTRACT_VERSION,
            capabilities: capabilities.into_iter().collect(),
        }
    }

    /// Whether this manifest advertises a capability.
    pub fn supports(&self, capability: Capability) -> bool {
        self.capabilities.contains(&capability)
    }

    /// Check protocol compatibility and fail explicitly for unsupported needs.
    pub fn negotiate(
        &self,
        required: impl IntoIterator<Item = Capability>,
    ) -> Result<(), CapabilityNegotiationError> {
        if self.contract_version != EXTENSION_CONTRACT_VERSION {
            return Err(CapabilityNegotiationError::UnsupportedContractVersion {
                found: self.contract_version,
                supported: EXTENSION_CONTRACT_VERSION,
            });
        }

        let missing: BTreeSet<_> = required
            .into_iter()
            .filter(|capability| !self.supports(*capability))
            .collect();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(CapabilityNegotiationError::UnsupportedCapabilities(missing))
        }
    }
}

/// A rejected extension contract or capability request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CapabilityNegotiationError {
    UnsupportedContractVersion { found: u16, supported: u16 },
    UnsupportedCapabilities(BTreeSet<Capability>),
}

impl std::fmt::Display for CapabilityNegotiationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedContractVersion { found, supported } => write!(
                formatter,
                "extension contract version {found} is unsupported (current version: {supported})"
            ),
            Self::UnsupportedCapabilities(capabilities) => write!(
                formatter,
                "extension does not support required capabilities: {capabilities:?}"
            ),
        }
    }
}

impl std::error::Error for CapabilityNegotiationError {}

/// JSON-RPC method handled by [`handle_contract_request`].
pub const NEGOTIATE_METHOD: &str = "axvora.negotiate";

pub(crate) const PARSE_ERROR: i64 = -32700;
pub(crate) const INVALID_REQUEST: i64 = -32600;
pub(crate) const METHOD_NOT_FOUND: i64 = -32601;
pub(crate) const INVALID_PARAMS: i64 = -32602;
pub(crate) const UNSUPPORTED_VERSION: i64 = -32001;
pub(crate) const MISSING_CAPABILITIES: i64 = -32002;

/// Handle one JSON-RPC 2.0 negotiation request line and return the
/// response line. Transport-agnostic (stdio, socket, or test harness):
/// the caller moves bytes, this function owns the contract semantics.
///
/// Request: `{"jsonrpc":"2.0","id":1,"method":"axvora.negotiate",
/// "params":{"manifest":{...},"required":["cancellation"]}}`
///
/// Success returns the negotiated (required) capabilities. Version and
/// capability mismatches are explicit errors, never silent fallbacks.
/// Malformed input yields an error response with `id: null` instead of
/// panicking, so one bad line cannot poison subsequent requests.
pub fn handle_contract_request(line: &str) -> String {
    let request: serde_json::Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(error) => {
            return error_response(
                serde_json::Value::Null,
                PARSE_ERROR,
                &format!("parse error: {error}"),
            );
        }
    };
    let id = request
        .get("id")
        .cloned()
        .unwrap_or(serde_json::Value::Null);

    if request.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
        return error_response(id, INVALID_REQUEST, "missing or invalid jsonrpc version");
    }
    if request.get("method").and_then(|v| v.as_str()) != Some(NEGOTIATE_METHOD) {
        return error_response(id, METHOD_NOT_FOUND, "method not found");
    }
    let params = match request.get("params") {
        Some(params) => params,
        None => return error_response(id, INVALID_PARAMS, "missing params"),
    };
    let manifest: CapabilityManifest = match params.get("manifest") {
        Some(value) => match serde_json::from_value::<CapabilityManifest>(value.clone()) {
            Ok(manifest) => manifest,
            Err(_) => return error_response(id, INVALID_PARAMS, "missing or malformed manifest"),
        },
        None => return error_response(id, INVALID_PARAMS, "missing or malformed manifest"),
    };
    let required: Vec<Capability> = match params.get("required") {
        Some(value) => match serde_json::from_value::<Vec<Capability>>(value.clone()) {
            Ok(required) => required,
            Err(_) => return error_response(id, INVALID_PARAMS, "malformed required"),
        },
        None => return error_response(id, INVALID_PARAMS, "missing required"),
    };

    match manifest.negotiate(required.iter().copied()) {
        Ok(()) => {
            let negotiated: BTreeSet<&Capability> = required.iter().collect();
            serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "contract_version": manifest.contract_version,
                    "negotiated": negotiated,
                }
            })
            .to_string()
        }
        Err(CapabilityNegotiationError::UnsupportedContractVersion { .. }) => {
            error_response(id, UNSUPPORTED_VERSION, "unsupported contract version")
        }
        Err(error @ CapabilityNegotiationError::UnsupportedCapabilities(_)) => {
            error_response(id, MISSING_CAPABILITIES, &error.to_string())
        }
    }
}

pub(crate) fn error_response(id: serde_json::Value, code: i64, message: &str) -> String {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiates_only_advertised_capabilities() {
        let manifest =
            CapabilityManifest::new([Capability::Cancellation, Capability::SessionRecovery]);

        assert!(manifest.negotiate([Capability::Cancellation]).is_ok());
        assert_eq!(
            manifest.negotiate([Capability::Streaming]),
            Err(CapabilityNegotiationError::UnsupportedCapabilities(
                [Capability::Streaming].into_iter().collect()
            ))
        );
    }

    #[test]
    fn rejects_unknown_contract_versions() {
        let mut manifest = CapabilityManifest::new([]);
        manifest.contract_version += 1;

        assert_eq!(
            manifest.negotiate([]),
            Err(CapabilityNegotiationError::UnsupportedContractVersion {
                found: EXTENSION_CONTRACT_VERSION + 1,
                supported: EXTENSION_CONTRACT_VERSION,
            })
        );
    }

    fn request(id: u64, manifest: &str, required: &str) -> String {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"axvora.negotiate","params":{{"manifest":{manifest},"required":{required}}}}}"#
        )
    }

    #[test]
    fn contract_request_negotiates_advertised_capabilities() -> Result<(), serde_json::Error> {
        let manifest =
            r#"{"contract_version":1,"capabilities":["cancellation","session_recovery"]}"#;
        let response: serde_json::Value = serde_json::from_str(&handle_contract_request(
            &request(7, manifest, r#"["cancellation"]"#),
        ))?;
        assert_eq!(response["id"], 7);
        assert_eq!(
            response["result"]["negotiated"],
            serde_json::json!(["cancellation"])
        );
        assert!(response.get("error").is_none());
        Ok(())
    }

    #[test]
    fn contract_request_rejects_unknown_version_and_missing_capability() {
        let future = r#"{"contract_version":99,"capabilities":["cancellation"]}"#;
        let response: serde_json::Value =
            serde_json::from_str(&handle_contract_request(&request(1, future, "[]")))
                .unwrap_or(serde_json::Value::Null);
        assert_eq!(response["error"]["code"], UNSUPPORTED_VERSION);

        let limited = r#"{"contract_version":1,"capabilities":["embeddings"]}"#;
        let response: serde_json::Value = serde_json::from_str(&handle_contract_request(&request(
            2,
            limited,
            r#"["filesystem_access"]"#,
        )))
        .unwrap_or(serde_json::Value::Null);
        assert_eq!(response["error"]["code"], MISSING_CAPABILITIES);
    }

    #[test]
    fn contract_request_isolates_malformed_lines() {
        // A bad line yields an id-null parse error and the next valid
        // request on the same stream still succeeds (failure isolation).
        let lines = [
            "not json".to_string(),
            request(
                3,
                r#"{"contract_version":1,"capabilities":["cancellation"]}"#,
                r#"["cancellation"]"#,
            ),
            r#"{"jsonrpc":"2.0","id":4,"method":"axvora.unknown","params":{}}"#.to_string(),
        ];
        let responses: Vec<serde_json::Value> = lines
            .iter()
            .map(|line| {
                serde_json::from_str(&handle_contract_request(line))
                    .unwrap_or(serde_json::Value::Null)
            })
            .collect();
        assert_eq!(responses[0]["error"]["code"], PARSE_ERROR);
        assert!(responses[0]["id"].is_null());
        assert_eq!(
            responses[1]["result"]["negotiated"],
            serde_json::json!(["cancellation"])
        );
        assert_eq!(responses[2]["error"]["code"], METHOD_NOT_FOUND);
    }

    #[test]
    fn capability_manifest_has_stable_wire_names() -> Result<(), serde_json::Error> {
        let manifest = CapabilityManifest::new([Capability::SessionRecovery]);

        assert_eq!(
            serde_json::to_string(&manifest)?,
            r#"{"contract_version":1,"capabilities":["session_recovery"]}"#
        );
        Ok(())
    }
}
