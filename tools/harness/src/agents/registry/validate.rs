//! Configuration validation for runtimes, routing rules, and workflows.

use std::collections::BTreeSet;

use crate::{
    agents::ids::{AgentId, RuntimeId},
    model::{RuntimeSettings, WorkflowDefinition},
};

use super::AgentRegistry;

impl AgentRegistry {
    pub(super) fn validate_runtime_settings(&mut self, id: &RuntimeId, settings: &RuntimeSettings) {
        if settings.kind.trim().is_empty() {
            self.error(format!("runtime '{id}' has an empty kind"));
        }
        if settings.binary.trim().is_empty() {
            self.error(format!("runtime '{id}' has an empty binary"));
        }
        if settings.timeout_secs == 0 {
            self.error(format!("runtime '{id}' has a zero timeout"));
        }
        if settings.max_output_bytes == 0 {
            self.error(format!("runtime '{id}' has a zero output limit"));
        }
        let local: BTreeSet<_> = settings.local_providers.iter().collect();
        for provider in &settings.external_providers {
            if local.contains(provider) {
                self.error(format!(
                    "runtime '{id}' declares provider '{provider}' as both local and external"
                ));
            }
        }
    }

    pub(super) fn validate_routing(&mut self) {
        if let Some(default) = &self.routing.default_agent {
            match AgentId::new(default.clone()) {
                Ok(default) if !self.agents.contains_key(&default) => {
                    self.warn(format!(
                        "routing default agent '{default}' is not configured"
                    ));
                }
                Ok(_) => {}
                Err(error) => self.error(format!("routing default agent is invalid: {error}")),
            }
        }
        let rules = self.routing.rules.clone();
        for (name, rule) in &rules {
            for agent in rule.prefer.iter().chain(rule.deny.iter()) {
                if !self.agents.keys().any(|id| id.as_str() == agent.as_str()) {
                    self.warn(format!(
                        "routing rule '{name}' references unknown agent '{agent}'"
                    ));
                }
            }
        }
    }

    pub(super) fn validate_workflows(&mut self) {
        let workflows = self.workflows.clone();
        for (name, workflow) in &workflows {
            let mut seen = BTreeSet::new();
            for stage in &workflow.stages {
                if stage.name.trim().is_empty() || !seen.insert(stage.name.clone()) {
                    self.error(format!(
                        "workflow '{name}' has a duplicate or empty stage name"
                    ));
                    continue;
                }
                for dependency in &stage.depends_on {
                    if !workflow
                        .stages
                        .iter()
                        .any(|other| &other.name == dependency)
                    {
                        self.error(format!(
                            "workflow '{name}' stage '{}' depends on unknown stage '{dependency}'",
                            stage.name
                        ));
                    }
                }
                if let Some(agent) = &stage.agent
                    && !self.agents.keys().any(|id| id.as_str() == agent.as_str())
                {
                    self.error(format!(
                        "workflow '{name}' stage '{}' references unknown agent '{agent}'",
                        stage.name
                    ));
                }
            }
            self.check_acyclic(name, workflow);
        }
    }

    fn check_acyclic(&mut self, name: &str, workflow: &WorkflowDefinition) {
        fn visit<'a>(
            stage: &'a str,
            workflow: &'a WorkflowDefinition,
            visiting: &mut BTreeSet<&'a str>,
            done: &mut BTreeSet<&'a str>,
        ) -> bool {
            if done.contains(stage) {
                return true;
            }
            if !visiting.insert(stage) {
                return false;
            }
            let Some(definition) = workflow.stages.iter().find(|entry| entry.name == stage) else {
                return true;
            };
            for dependency in &definition.depends_on {
                if !visit(dependency, workflow, visiting, done) {
                    return false;
                }
            }
            visiting.remove(stage);
            done.insert(stage);
            true
        }
        let mut visiting = BTreeSet::new();
        let mut done = BTreeSet::new();
        for stage in &workflow.stages {
            if !visit(&stage.name, workflow, &mut visiting, &mut done) {
                self.error(format!("workflow '{name}' has a dependency cycle"));
                return;
            }
        }
    }
}
