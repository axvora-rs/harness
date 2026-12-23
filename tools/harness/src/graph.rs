//! Dependency graph validation and readiness selection.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::model::{RequirementStatus, RequirementsFile, Task, TaskStatus, TasksFile};

/// Severity of a graph finding.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum IssueSeverity {
    Error,
    Warning,
}

/// One dependency-graph finding.
#[derive(Clone, Debug)]
pub struct GraphIssue {
    pub severity: IssueSeverity,
    pub message: String,
}

impl GraphIssue {
    fn error(message: impl Into<String>) -> Self {
        Self {
            severity: IssueSeverity::Error,
            message: message.into(),
        }
    }

    fn warning(message: impl Into<String>) -> Self {
        Self {
            severity: IssueSeverity::Warning,
            message: message.into(),
        }
    }
}

/// Return a cycle path when the directed graph is cyclic.
pub fn detect_cycle(nodes: &BTreeMap<String, Vec<String>>) -> Option<Vec<String>> {
    #[derive(Clone, Copy, PartialEq)]
    enum Color {
        White,
        Grey,
        Black,
    }
    let mut colors: BTreeMap<String, Color> = nodes
        .keys()
        .map(|node| (node.clone(), Color::White))
        .collect();
    let mut stack: Vec<String> = Vec::new();

    fn visit(
        node: &str,
        nodes: &BTreeMap<String, Vec<String>>,
        colors: &mut BTreeMap<String, Color>,
        stack: &mut Vec<String>,
    ) -> Option<Vec<String>> {
        colors.insert(node.to_owned(), Color::Grey);
        stack.push(node.to_owned());
        if let Some(edges) = nodes.get(node) {
            for edge in edges {
                match colors.get(edge).copied().unwrap_or(Color::White) {
                    Color::White => {
                        if let Some(cycle) = visit(edge, nodes, colors, stack) {
                            return Some(cycle);
                        }
                    }
                    Color::Grey => {
                        let position = stack.iter().position(|item| item == edge).unwrap_or(0);
                        let mut cycle = stack[position..].to_vec();
                        cycle.push(edge.clone());
                        return Some(cycle);
                    }
                    Color::Black => {}
                }
            }
        }
        stack.pop();
        colors.insert(node.to_owned(), Color::Black);
        None
    }

    for node in nodes.keys() {
        if colors.get(node).copied().unwrap_or(Color::White) == Color::White
            && let Some(cycle) = visit(node, nodes, &mut colors, &mut stack)
        {
            return Some(cycle);
        }
    }
    None
}

/// Validate registry dependencies: unknown references, cycles, duplicates.
pub fn validate_requirements(requirements: &RequirementsFile) -> Vec<GraphIssue> {
    let mut issues = Vec::new();
    let mut seen = BTreeSet::new();
    let mut nodes: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for requirement in &requirements.requirements {
        if !seen.insert(requirement.id.clone()) {
            issues.push(GraphIssue::error(format!(
                "duplicate requirement id {}",
                requirement.id
            )));
        }
        nodes.insert(requirement.id.clone(), requirement.dependencies.clone());
        if requirement.acceptance.is_empty() {
            issues.push(GraphIssue::warning(format!(
                "{} has no acceptance criteria",
                requirement.id
            )));
        }
        if requirement.gates.is_empty() {
            issues.push(GraphIssue::warning(format!(
                "{} declares no quality gates",
                requirement.id
            )));
        }
    }

    for requirement in &requirements.requirements {
        for dependency in &requirement.dependencies {
            match requirements.by_id(dependency) {
                None => issues.push(GraphIssue::error(format!(
                    "{} depends on unknown requirement {dependency}",
                    requirement.id
                ))),
                Some(dep) if dep.status == RequirementStatus::Retired => {
                    issues.push(GraphIssue::warning(format!(
                        "{} depends on retired requirement {dependency}",
                        requirement.id
                    )));
                }
                Some(_) => {}
            }
        }
    }

    if let Some(cycle) = detect_cycle(&nodes) {
        issues.push(GraphIssue::error(format!(
            "requirement dependency cycle: {}",
            cycle.join(" -> ")
        )));
    }
    issues
}

/// Validate task dependencies against the registry.
pub fn validate_tasks(tasks: &TasksFile, requirements: &RequirementsFile) -> Vec<GraphIssue> {
    let mut issues = Vec::new();
    let mut seen = BTreeSet::new();
    let mut nodes: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for task in &tasks.tasks {
        if !seen.insert(task.id.clone()) {
            issues.push(GraphIssue::error(format!("duplicate task id {}", task.id)));
        }
        if requirements.by_id(&task.requirement).is_none() {
            issues.push(GraphIssue::error(format!(
                "{} references unknown requirement {}",
                task.id, task.requirement
            )));
        }
        nodes.insert(task.id.clone(), task.dependencies.clone());
        if matches!(
            task.status,
            TaskStatus::Pending | TaskStatus::Ready | TaskStatus::InProgress
        ) && task.attempts >= task.max_attempts
            && task.status != TaskStatus::InProgress
        {
            issues.push(GraphIssue::warning(format!(
                "{} exhausted its attempt budget but is still {}",
                task.id,
                task.status.as_str()
            )));
        }
    }

    for task in &tasks.tasks {
        for dependency in &task.dependencies {
            if tasks.by_id(dependency).is_none() {
                issues.push(GraphIssue::error(format!(
                    "{} depends on unknown task {dependency}",
                    task.id
                )));
            }
        }
    }

    if let Some(cycle) = detect_cycle(&nodes) {
        issues.push(GraphIssue::error(format!(
            "task dependency cycle: {}",
            cycle.join(" -> ")
        )));
    }
    issues
}

/// A task is ready when every dependency task is verified.
pub fn dependencies_satisfied(task: &Task, tasks: &TasksFile) -> bool {
    task.dependencies.iter().all(|dependency| {
        tasks
            .by_id(dependency)
            .is_some_and(|dependency_task| dependency_task.status == TaskStatus::Verified)
    })
}

/// Promote eligible `PENDING` tasks to `READY`. Never demotes.
pub fn refresh_readiness(tasks: &mut TasksFile) -> Vec<String> {
    let mut promoted = Vec::new();
    let verified: BTreeSet<String> = tasks
        .tasks
        .iter()
        .filter(|task| task.status == TaskStatus::Verified)
        .map(|task| task.id.clone())
        .collect();
    for task in &mut tasks.tasks {
        if task.status != TaskStatus::Pending {
            continue;
        }
        let all_verified = task
            .dependencies
            .iter()
            .all(|dependency| verified.contains(dependency));
        if all_verified {
            task.status = TaskStatus::Ready;
            task.updated_at = crate::store::now_rfc3339();
            promoted.push(task.id.clone());
        }
    }
    promoted
}

/// Select the next ready task by priority and registry order.
pub fn next_ready<'a>(tasks: &'a TasksFile, requirements: &RequirementsFile) -> Option<&'a Task> {
    tasks
        .tasks
        .iter()
        // Uncertain recoveries are never auto-retried: an explicit
        // `task start <id>` / `task retry` must acknowledge them first.
        .filter(|task| task.status == TaskStatus::Ready && !task.execution_uncertain)
        .min_by_key(|task| {
            (
                task.priority,
                requirements
                    .index_of(&task.requirement)
                    .unwrap_or(usize::MAX),
                task.id.clone(),
            )
        })
}

/// Count tasks per status.
pub fn status_counts(tasks: &TasksFile) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for task in &tasks.tasks {
        *counts.entry(task.status.as_str().to_owned()).or_insert(0) += 1;
    }
    counts
}
