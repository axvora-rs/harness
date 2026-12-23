//! Authorization and input validation at the stdio boundary.

use std::path::Path;
use std::sync::OnceLock;

use serde_json::Value;

use crate::error::{HarnessError, Result};
use crate::model::McpToolPolicy;
use crate::routing::{Action, AllowList, Authorization, ResourceId, ResourceKind};
use crate::store::Harness;

mod managed;

const READ_ONLY: &[&str] = &[
    "axvora_echo",
    "axvora_capabilities",
    "axvora_workspace",
    "axvora_goal_list",
    "axvora_goal_next",
    "axvora_task_context",
    "axvora_learn_recall",
    "axvora_collab_status",
    "axvora_collab_inbox",
    "axvora_handoff",
    "axvora_task_show",
    "axvora_evidence_list",
    "axvora_verify",
];

pub(super) fn catalog() -> &'static [Value] {
    static TOOLS: OnceLock<Vec<Value>> = OnceLock::new();
    TOOLS.get_or_init(|| {
        let mut tools = crate::mcp::advertised_tools();
        tools.extend(crate::ecosystem::mcp_tools());
        tools.extend(crate::mcp_harness_tools::tools());
        tools
    })
}

pub(super) fn ecosystem_arguments(
    root: &Path,
    agent: Option<&str>,
    name: &str,
    arguments: &Value,
) -> Result<Value> {
    let path = arguments["project_root"]
        .as_str()
        .ok_or_else(|| HarnessError::Usage("project_root is required".to_owned()))?;
    let ecosystem = crate::ecosystem::Ecosystem::discover_from(root, None)?;
    if Path::new(path).canonicalize()? != ecosystem.root() {
        return Err(HarnessError::Refused(
            "project_root is outside this server's ecosystem".to_owned(),
        ));
    }
    let harness = Harness::open(root)?;
    harness.set_agent(agent);
    let identity = harness.current_identity()?;
    let mut bound = arguments.clone();
    if name == "axvora_eco_register" {
        let bound_agent = harness.agent_name().unwrap_or_else(|| "default".to_owned());
        if arguments["agent"]
            .as_str()
            .is_some_and(|value| value != bound_agent)
            || arguments["session"]
                .as_str()
                .is_some_and(|value| identity.as_ref().is_none_or(|(id, _)| id != value))
        {
            return Err(HarnessError::Refused(
                "agent or session does not match this server".to_owned(),
            ));
        }
        let session = harness.ensure_session(None)?;
        bound["session"] = session.into();
        bound["agent"] = bound_agent.into();
    } else if !matches!(name, "axvora_eco_status" | "axvora_eco_board") {
        let Some((session, _)) = identity else {
            return Err(HarnessError::Refused(
                "register this server's session first".to_owned(),
            ));
        };
        if arguments["session"].as_str() != Some(session.as_str()) {
            return Err(HarnessError::Refused(
                "session does not match this server".to_owned(),
            ));
        }
    }
    Ok(bound)
}

pub(super) fn name(tool: &Value) -> &str {
    tool["name"].as_str().unwrap_or_default()
}

pub(super) struct Access {
    grants: AllowList,
    explicit: Vec<String>,
}

impl Access {
    pub(super) fn load(root: &Path) -> Result<Self> {
        let policy = if root.join(".harness/config.toml").try_exists()? {
            Harness::open(root)?.config_file.mcp_tools
        } else {
            McpToolPolicy::default()
        };
        Self::from_policies(policy, managed::load()?)
    }

    fn from_policies(policy: McpToolPolicy, managed: managed::Tools) -> Result<Self> {
        for entry in policy
            .allow
            .iter()
            .chain(&policy.deny)
            .chain(managed.allow.iter().flatten())
            .chain(&managed.deny)
        {
            if !catalog().iter().any(|tool| name(tool) == entry) {
                return Err(HarnessError::Config(format!(
                    "unknown MCP tool in policy: {entry}"
                )));
            }
        }
        let mut grants = AllowList::new();
        for tool in catalog() {
            let name = name(tool);
            if (READ_ONLY.contains(&name) || policy.allow.iter().any(|entry| entry == name))
                && !policy.deny.iter().any(|entry| entry == name)
                && !managed.deny.iter().any(|entry| entry == name)
                && managed
                    .allow
                    .as_ref()
                    .is_none_or(|allowed| allowed.iter().any(|entry| entry == name))
            {
                grants = grants.allow_for(&format!("mcp_tool:{name}"), &[Action::Execute]);
            }
        }
        Ok(Self {
            grants,
            explicit: policy.allow,
        })
    }

    pub(super) fn permits(&self, name: &str) -> bool {
        ResourceId::new(ResourceKind::McpTool, name)
            .is_ok_and(|id| self.grants.authorize(&id, Action::Execute))
    }

    pub(super) fn check(&self, name: &str, arguments: &Value) -> Result<()> {
        if !self.permits(name) {
            return Err(HarnessError::Refused(format!(
                "{name} is denied; review [mcp_tools] in .harness/config.toml"
            )));
        }
        let mutating = match name {
            "axvora_goal_next" => arguments["compose"].as_bool() == Some(true),
            "axvora_collab_inbox" => arguments["ack"].as_bool() == Some(true),
            "axvora_verify" => arguments["dry_run"].as_bool() == Some(false),
            _ => false,
        };
        // A conditional write requires a grant even when its read variant is public.
        if mutating && !self.explicitly_allowed(name) {
            return Err(HarnessError::Refused(format!(
                "{name} write requires an explicit [mcp_tools].allow grant"
            )));
        }
        let tool = catalog()
            .iter()
            .find(|tool| self::name(tool) == name)
            .ok_or_else(|| HarnessError::Usage("unknown tool".to_owned()))?;
        validate(&tool["inputSchema"], arguments)
    }

    fn explicitly_allowed(&self, name: &str) -> bool {
        self.explicit.iter().any(|entry| entry == name)
    }
}

fn validate(schema: &Value, arguments: &Value) -> Result<()> {
    let invalid =
        || HarnessError::Usage("arguments do not match the advertised tool schema".to_owned());
    let object = arguments.as_object().ok_or_else(invalid)?;
    let properties = schema["properties"].as_object().ok_or_else(invalid)?;
    if schema["required"].as_array().is_some_and(|required| {
        required
            .iter()
            .any(|key| key.as_str().is_none_or(|key| !object.contains_key(key)))
    }) {
        return Err(invalid());
    }
    for (key, value) in object {
        let rule = properties.get(key).ok_or_else(invalid)?;
        let valid = match rule["type"].as_str() {
            Some("string") => value.as_str().is_some_and(|text| text.len() <= 16_384),
            Some("boolean") => value.is_boolean(),
            Some("integer") => value.as_u64().is_some_and(|n| {
                rule["minimum"].as_u64().is_none_or(|min| n >= min)
                    && rule["maximum"].as_u64().is_none_or(|max| n <= max)
            }),
            Some("array") => value.as_array().is_some_and(|items| {
                items.len() <= 256
                    && items
                        .iter()
                        .all(|item| item.as_str().is_some_and(|text| text.len() <= 16_384))
            }),
            _ => false,
        };
        if !valid
            || rule["enum"]
                .as_array()
                .is_some_and(|values| !values.contains(value))
        {
            return Err(invalid());
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn managed_policy_only_restricts_project_grants() {
        let project = McpToolPolicy {
            allow: vec!["axvora_goal_lease".into()],
            deny: vec!["axvora_workspace".into()],
        };
        let managed = managed::Tools {
            allow: Some(vec!["axvora_workspace".into(), "axvora_goal_lease".into()]),
            deny: vec!["axvora_goal_lease".into()],
        };
        let access = Access::from_policies(project, managed).expect("policy");
        assert!(!access.permits("axvora_workspace"));
        assert!(!access.permits("axvora_goal_lease"));
        assert!(!access.permits("axvora_echo"));
    }

    #[test]
    fn conditional_writes_and_invalid_arguments_are_refused() {
        let access = Access::from_policies(McpToolPolicy::default(), managed::Tools::default())
            .expect("policy");
        assert!(access.check("axvora_goal_next", &json!({})).is_ok());
        assert!(
            access
                .check("axvora_goal_next", &json!({"compose": true}))
                .is_err()
        );
        assert!(
            access
                .check("axvora_workspace", &json!({"unexpected": true}))
                .is_err()
        );
        assert!(
            access
                .check("axvora_goal_next", &json!({"compose": "true"}))
                .is_err()
        );
    }
}
