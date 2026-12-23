//! Rendering of a validated [`TaskScope`] into an OpenCode configuration document.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use super::TaskScope;
use super::types::MAX_NAME_BYTES;
use crate::opencode::error::OpenCodeError;

/// Provider identity and optional local endpoint for rendering.
pub(crate) struct ProviderSelection<'a> {
    pub provider_id: &'a str,
    pub provider_name: &'a str,
    pub model_id: &'a str,
    pub model: &'a str,
    pub endpoint: Option<&'a str>,
}

pub(super) fn render(
    scope: &TaskScope,
    provider: &ProviderSelection<'_>,
    instructions: &[String],
) -> Result<String, OpenCodeError> {
    scope.validate()?;
    if let Some(entry) = scope.provider() {
        entry.validate(provider.model_id)?;
    }
    let mut root = Map::new();
    root.insert(
        "$schema".to_owned(),
        json!("https://opencode.ai/config.json"),
    );
    root.insert("model".to_owned(), json!(provider.model));
    if let Some(providers) = providers(scope, provider) {
        root.insert("providers".to_owned(), providers);
    }
    root.insert("agents".to_owned(), agents(scope, provider));
    root.insert(
        "mcp".to_owned(),
        json!({
            "servers": scope
                .mcp_servers()
                .map(|(name, entry)| {
                    let mut value = entry.render();
                    value["codemode"] = json!(false);
                    (name.clone(), value)
                })
                .collect::<Map<String, Value>>(),
        }),
    );
    root.insert(
        "skills".to_owned(),
        json!(
            scope
                .skills()
                .map(|skill| skill.directory.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        ),
    );
    root.insert("instructions".to_owned(), json!(instructions));
    root.insert("plugins".to_owned(), json!(scope.plugins()));
    root.insert("policies".to_owned(), policies(scope, provider.provider_id));
    serde_json::to_string(&Value::Object(root)).map_err(|_| OpenCodeError::InvalidConfig)
}

fn providers(scope: &TaskScope, provider: &ProviderSelection<'_>) -> Option<Value> {
    let mut value = Map::new();
    if let Some(endpoint) = provider.endpoint {
        value.insert("name".to_owned(), json!(provider.provider_name));
        value.insert(
            "package".to_owned(),
            json!("@opencode/ai/providers/openai-compatible"),
        );
        value.insert(
            "settings".to_owned(),
            json!({"baseURL": format!("{}/v1", endpoint.trim_end_matches('/'))}),
        );
    }
    let scoped = scope
        .provider()
        .filter(|entry| provider.endpoint.is_none() && entry.name == provider.provider_id);
    if let Some(entry) = scoped {
        value.insert("name".to_owned(), json!(entry.name));
        if let Some(base_url) = &entry.base_url {
            value.insert(
                "settings".to_owned(),
                json!({"baseURL": base_url.trim_end_matches('/')}),
            );
        }
        value.insert(
            "models".to_owned(),
            Value::Object(
                entry
                    .models
                    .iter()
                    .map(|model| (model.clone(), json!({"name": model})))
                    .collect(),
            ),
        );
    } else if provider.endpoint.is_some() {
        let mut models = Map::new();
        models.insert(
            provider.model_id.to_owned(),
            json!({ "name": provider.model_id }),
        );
        value.insert("models".to_owned(), Value::Object(models));
    }
    if value.is_empty() {
        return None;
    }
    let mut providers = Map::new();
    providers.insert(provider.provider_id.to_owned(), Value::Object(value));
    Some(Value::Object(providers))
}

fn agents(scope: &TaskScope, provider: &ProviderSelection<'_>) -> Value {
    let mut agent = Map::new();
    agent.insert(
        "model".to_owned(),
        json!({"providerID": provider.provider_id, "model": provider.model_id}),
    );
    if let Some(steps) = scope.max_steps() {
        agent.insert("steps".to_owned(), json!(steps));
    }
    if scope.native_tools().is_some() || scope.mcp_servers().next().is_some() {
        let mut rules = scope.native_tools().map_or_else(Vec::new, permission_rules);
        for (server, _) in scope.mcp_servers() {
            let prefix = normalized(server);
            rules.push(json!({"action": format!("{prefix}_*"), "resource": "*", "effect": "deny"}));
            if let Some(tools) = scope.mcp_tools().get(server) {
                for tool in tools {
                    rules.push(json!({
                        "action": format!("{prefix}_{}", normalized(tool)),
                        "resource": "*", "effect": "allow"
                    }));
                }
            }
        }
        agent.insert("permissions".to_owned(), Value::Array(rules));
    }
    let name = scope
        .agent()
        .filter(|agent| agent.len() <= MAX_NAME_BYTES)
        .unwrap_or("axvora-task");
    let mut agents = Map::new();
    agents.insert(name.to_owned(), Value::Object(agent));
    Value::Object(agents)
}

/// Deny-all then allow-selected policies. Later entries win in one document,
/// so the allow must follow the deny.
fn policies(scope: &TaskScope, provider_id: &str) -> Value {
    let mut policies = Vec::new();
    let mut grant = |action: &str, allowed: &[String]| {
        policies.push(json!({"action": action, "resource": "*", "effect": "deny"}));
        for resource in allowed {
            policies.push(json!({"action": action, "resource": resource, "effect": "allow"}));
        }
    };
    grant("provider.use", &[provider_id.to_owned()]);
    grant(
        "mcp.use",
        &scope
            .mcp_servers()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>(),
    );
    grant(
        "skill.use",
        &scope
            .skills()
            .map(|skill| skill.id.clone())
            .collect::<Vec<_>>(),
    );
    grant("plugin.use", scope.plugins());
    Value::Array(policies)
}

fn normalized(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

fn permission_rules(tools: &BTreeSet<String>) -> Vec<Value> {
    let mut rules = vec![json!({"action": "*", "resource": "*", "effect": "deny"})];
    for tool in tools {
        rules.push(json!({"action": tool, "resource": "*", "effect": "allow"}));
    }
    rules
}
