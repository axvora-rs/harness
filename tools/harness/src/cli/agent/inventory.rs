//! Inventory, inspection, and doctor output.

use super::*;

pub(super) fn discover(h: &Harness, runtime: Option<&str>, json: bool) -> Result<()> {
    let filter = runtime_filter(runtime)?;
    let registry = registry(h);
    let runtimes: Vec<_> = registry
        .runtimes()
        .filter(|entry| filter.as_ref().is_none_or(|id| id == &entry.id))
        .map(|entry| {
            serde_json::json!({
                "id": entry.id,
                "kind": entry.descriptor.kind,
                "health": entry.health,
                "version": entry.version,
                "binary": entry.binary,
                "capabilities": entry.descriptor.capabilities,
                "models_observed": entry.models_observed,
                "models": entry.models.iter().map(|model| &model.model).collect::<Vec<_>>(),
                "agents_observed": entry.agents_observed,
                "agents": entry.agents.iter().map(|agent| &agent.id).collect::<Vec<_>>(),
            })
        })
        .collect();
    if json {
        crate::cli::print_json(&serde_json::json!({
            "runtimes": runtimes,
            "issues": registry.issues(),
        }))
    } else {
        for runtime in &runtimes {
            println!(
                "{} [{}] {:?} version={} models={} agents={}",
                runtime["id"].as_str().unwrap_or(""),
                runtime["kind"].as_str().unwrap_or(""),
                runtime["health"],
                runtime["version"].as_str().unwrap_or("-"),
                runtime["models"].as_array().map(Vec::len).unwrap_or(0),
                runtime["agents"].as_array().map(Vec::len).unwrap_or(0),
            );
            if let Some(models) = runtime["models"].as_array() {
                for model in models {
                    println!("  model {}", model.as_str().unwrap_or(""));
                }
            }
            if let Some(agents) = runtime["agents"].as_array() {
                for agent in agents {
                    println!("  agent {}", agent.as_str().unwrap_or(""));
                }
            }
        }
        print_issues(&registry);
        Ok(())
    }
}

#[derive(Serialize)]
struct AgentListEntry {
    id: String,
    source: InventorySource,
    enabled: bool,
    runtime: Option<String>,
    model: Option<String>,
    profile: Option<String>,
    priority: i32,
    capabilities: Vec<Capability>,
}

pub(super) fn list(h: &Harness, runtime: Option<&str>, json: bool) -> Result<()> {
    let filter = runtime_filter(runtime)?;
    let registry = registry(h);
    let agents: Vec<AgentListEntry> = registry
        .agents()
        .filter(|entry| {
            filter.as_ref().is_none_or(|id| {
                entry
                    .definition
                    .runtime
                    .as_deref()
                    .is_some_and(|configured| configured == id.as_str())
            })
        })
        .map(|entry| AgentListEntry {
            id: entry.id.to_string(),
            source: entry.source,
            enabled: entry.definition.enabled,
            runtime: entry.definition.runtime.clone(),
            model: entry.definition.model.clone(),
            profile: entry.definition.profile.clone(),
            priority: entry.definition.priority,
            capabilities: entry.definition.capabilities.clone(),
        })
        .collect();
    if json {
        crate::cli::print_json(&agents)
    } else {
        for agent in agents {
            println!(
                "{} [{:?}] enabled={} runtime={} model={} profile={} priority={}",
                agent.id,
                agent.source,
                agent.enabled,
                agent.runtime.as_deref().unwrap_or("-"),
                agent.model.as_deref().unwrap_or("-"),
                agent.profile.as_deref().unwrap_or("-"),
                agent.priority
            );
        }
        Ok(())
    }
}

pub(super) fn doctor(h: &Harness, json: bool) -> Result<()> {
    let registry = registry(h);
    let runtimes: Vec<_> = registry
        .runtimes()
        .map(|entry| {
            serde_json::json!({
                "id": entry.id,
                "health": entry.health,
                "local_providers": entry.settings.local_providers,
                "external_providers": entry.settings.external_providers,
            })
        })
        .collect();
    let errors = registry
        .issues()
        .iter()
        .filter(|issue| issue.severity == crate::agents::registry::IssueSeverity::Error)
        .count();
    if json {
        crate::cli::print_json(&serde_json::json!({
            "ok": registry.is_valid(),
            "runtimes": runtimes,
            "issues": registry.issues(),
            "discovery_warnings": registry.discovery_warnings(),
        }))?;
    } else {
        for runtime in &runtimes {
            println!(
                "runtime {} {}",
                runtime["id"].as_str().unwrap_or(""),
                runtime["health"]
            );
        }
        print_issues(&registry);
        for warning in registry.discovery_warnings() {
            println!("warning: {warning}");
        }
    }
    if errors == 0 {
        Ok(())
    } else {
        Err(HarnessError::Config(format!(
            "agent doctor found {errors} error(s)"
        )))
    }
}

fn print_issues(registry: &AgentRegistry) {
    for issue in registry.issues() {
        println!("{:?}: {}", issue.severity, issue.message);
    }
}

pub(super) fn inspect(h: &Harness, agent: &str, json: bool) -> Result<()> {
    let id = AgentId::new(agent.to_owned())
        .map_err(|error| HarnessError::Usage(format!("invalid agent id: {error}")))?;
    let registry = registry(h);
    let entry = registry
        .agent(&id)
        .ok_or_else(|| HarnessError::Usage(format!("unknown agent {id}")))?;
    let model = entry
        .definition
        .model
        .as_ref()
        .and_then(|alias| crate::agents::ids::ModelAlias::new(alias.clone()).ok())
        .and_then(|alias| registry.model(&alias));
    if json {
        crate::cli::print_json(&serde_json::json!({
            "id": entry.id,
            "source": entry.source,
            "definition": entry.definition,
            "resolved_model": model.map(|model| &model.model),
        }))
    } else {
        println!("agent {} [{:?}]", entry.id, entry.source);
        println!(
            "  runtime: {}",
            entry.definition.runtime.as_deref().unwrap_or("-")
        );
        println!(
            "  model alias: {}",
            entry.definition.model.as_deref().unwrap_or("-")
        );
        println!(
            "  resolved model: {}",
            model
                .map(|model| model.model.to_string())
                .unwrap_or_else(|| "-".to_owned())
        );
        println!(
            "  profile: {}",
            entry.definition.profile.as_deref().unwrap_or("-")
        );
        println!("  enabled: {}", entry.definition.enabled);
        println!("  priority: {}", entry.definition.priority);
        println!(
            "  max data classification: {}",
            entry
                .definition
                .max_data_classification
                .map(DataClassification::as_str)
                .unwrap_or("-")
        );
        println!("  capabilities: {:?}", entry.definition.capabilities);
        Ok(())
    }
}
