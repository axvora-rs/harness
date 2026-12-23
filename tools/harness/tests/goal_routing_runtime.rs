//! Goal execution reaches agent capability routing and the supervised OpenCode
//! runtime through the mock CLI. No model or network is involved.

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::fs;

use axvora_harness::agents::{Usage, execution};
use axvora_harness::goal::{self, CreateRequest, RunRequest};
use axvora_harness::store;
use axvora_harness::tasks;

use support::MockMode;

const REQUIREMENTS: &str = r#"
schema = 1

[[requirements]]
id = "REQ-A"
title = "A"
gates = ["unit"]
implementation = ["src/a.rs"]
"#;

const GATES: &str = r#"
schema = 1

[[gates]]
id = "unit"
command = ["true"]
level = "unit"
required = true
"#;

fn config(binary: &std::path::Path) -> String {
    format!(
        r#"
[execution]
max_concurrent_agents = 1

[runtimes.opencode]
kind = "opencode"
binary = "{}"
local_providers = ["ollama"]
endpoint = "http://127.0.0.1:11434"
timeout_secs = 20
discover_models = false

[models.local]
model = "ollama/test:1b"

[agents.builder]
runtime = "opencode"
model = "local"

[routing]
default_agent = "builder"
default_data_classification = "restricted"
"#,
        binary.display()
    )
}

const ROUTED_REQUIREMENTS: &str = r#"
schema = 1

[[requirements]]
id = "REQ-A"
title = "A"
tags = ["tenancy"]
capabilities = ["tenancy"]
gates = ["unit"]
implementation = ["src/a.rs"]
"#;

const SKILL_LOCK: &str = r#"{
  "schema": 1,
  "skills": [
    {"name": "tenancy", "source": "project:.agents/skills/tenancy", "scope": "project", "compatibility": [], "activation": ["tenancy"], "review": "local-repository", "limitations": []},
    {"name": "audit", "source": "project:.agents/skills/audit", "scope": "project", "compatibility": [], "activation": ["tenancy"], "review": "local-repository", "limitations": [], "dependencies": ["skill:tenancy"]}
  ],
  "routes": [{"tag": "tenancy", "skills": ["audit"]}]
}"#;

const MCP_INVENTORY: &str = r#"{
  "servers": [
    {
      "name": "docs",
      "title": "Documentation",
      "revision": "docs-r1",
      "url": "https://mcp.example.test/docs",
      "tools": [
        {"server": "docs", "tool": "search", "description": "search documentation", "input_schema": "{}", "schema_revision": "search-s1", "server_revision": "docs-r1"},
        {"server": "docs", "tool": "write", "description": "write documentation", "input_schema": "{}", "schema_revision": "write-s1", "server_revision": "docs-r1"}
      ]
    },
    {
      "name": "github",
      "title": "GitHub",
      "revision": "github-r1",
      "url": "https://mcp.example.test/github",
      "tools": [
        {"server": "github", "tool": "create_issue", "description": "create an issue", "input_schema": "{}", "schema_revision": "issue-s1", "server_revision": "github-r1"}
      ]
    }
  ]
}"#;

fn routed_config(binary: &std::path::Path) -> String {
    format!(
        r#"
[execution]
max_concurrent_agents = 1

[goals]
mcp_inventory = ".harness/mcp-inventory.json"
mcp_allow = ["mcp_server:docs", "mcp_tool:*"]
max_mcp_tools = 4

[runtimes.opencode]
kind = "opencode"
binary = "{}"
local_providers = ["ollama"]
endpoint = "http://127.0.0.1:11434"
timeout_secs = 20
discover_models = false

[models.local]
model = "ollama/test:1b"

[agents.builder]
runtime = "opencode"
model = "local"

[routing]
default_agent = "builder"
default_data_classification = "restricted"
"#,
        binary.display()
    )
}

#[test]
fn goal_execution_routes_skills_and_mcp_tools_into_the_runtime_configuration() {
    let directory = tempfile::tempdir().expect("temp dir");
    let script = support::mock_opencode(directory.path(), MockMode::Capture);
    store::init(directory.path()).expect("init");
    for skill in ["tenancy", "audit"] {
        let path = directory.path().join(format!(".agents/skills/{skill}"));
        fs::create_dir_all(&path).expect("skill dir");
        fs::write(
            path.join("SKILL.md"),
            format!(
                "---\nname: {skill}\ndescription: {skill} guidance\ncapabilities: tenancy\n---\n# {skill}\n"
            ),
        )
        .expect("skill");
    }
    fs::write(
        directory.path().join(".harness/requirements.toml"),
        ROUTED_REQUIREMENTS,
    )
    .expect("requirements");
    fs::write(directory.path().join(".harness/quality-gates.toml"), GATES).expect("gates");
    fs::write(
        directory.path().join(".harness/skill-lock.json"),
        SKILL_LOCK,
    )
    .expect("lock");
    fs::write(
        directory.path().join(".harness/mcp-inventory.json"),
        MCP_INVENTORY,
    )
    .expect("inventory");
    fs::write(
        directory.path().join(".harness/config.toml"),
        routed_config(&script),
    )
    .expect("config");
    let h = store::Harness::open(directory.path()).expect("open");
    tasks::sync(&h).expect("sync");

    let goal = goal::create(
        &h,
        CreateRequest {
            title: "Routing goal".to_owned(),
            objective: "Search documentation for tenant isolation".to_owned(),
            requirements: vec!["REQ-A".to_owned()],
            acceptance: Vec::new(),
            repositories: Vec::new(),
            paths: Vec::new(),
            token_limit: None,
            model_call_limit: None,
            attempt_limit: None,
            duration_limit_secs: None,
        },
    )
    .expect("goal");
    goal::activate(&h, &goal.id, "user", Some("approved")).expect("activate");

    let outcome = goal::run_runtime(
        &h,
        &goal.id,
        RunRequest {
            agent: None,
            tokens: 100,
            calls: 1,
            timeout_secs: Some(10),
        },
    )
    .expect("goal runtime run");
    assert!(outcome.success, "mock runtime succeeds");
    assert_eq!(outcome.task_status, "IMPLEMENTED");

    // Generated configuration captured from the actual process environment.
    let document: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(directory.path().join("opencode-capture/document.json"))
            .expect("captured document"),
    )
    .expect("json");
    let skills = document["skills"].as_array().expect("skills");
    assert_eq!(
        skills.len(),
        2,
        "only routed skills are exposed: {skills:?}"
    );
    assert!(
        skills
            .iter()
            .any(|s| s.as_str().unwrap_or_default().ends_with("tenancy"))
    );
    assert!(
        skills
            .iter()
            .any(|s| s.as_str().unwrap_or_default().ends_with("audit"))
    );
    let servers = document["mcp"]["servers"].as_object().expect("servers");
    assert!(servers.contains_key("docs"));
    assert!(
        !servers.contains_key("github"),
        "unauthorized server must be absent"
    );
    assert_eq!(
        servers["docs"]["url"], "https://mcp.example.test/docs",
        "the concrete inventory definition is rendered"
    );
    let instructions = document["instructions"].as_array().expect("instructions");
    assert_eq!(instructions.len(), 2, "mandatory instructions preserved");
    let first = instructions[0].as_str().expect("instruction path");
    let text = fs::read_to_string(
        directory
            .path()
            .join("opencode-capture/instructions")
            .join(std::path::Path::new(first).file_name().expect("file name")),
    )
    .expect("inline instruction materialized in the run directory");
    assert!(text.contains("never removed by ranking"));
    let policies = document["policies"].as_array().expect("policies");
    assert!(policies.iter().any(|policy| {
        policy["action"] == "mcp.use" && policy["resource"] == "*" && policy["effect"] == "deny"
    }));
    assert!(policies.iter().any(|policy| {
        policy["action"] == "mcp.use" && policy["resource"] == "docs" && policy["effect"] == "allow"
    }));

    // Routing provenance is persisted with the prompt record.
    let recorded = goal::show(&h, &goal.id).expect("show");
    let routing = recorded.prompts[0].routing.as_ref().expect("routing");
    assert!(routing.selected.iter().any(|id| id == "skill:audit"));
    assert!(routing.selected.iter().any(|id| id == "skill:tenancy"));
    assert!(routing.selected.iter().any(|id| id == "mcp_server:docs"));
    assert!(
        routing
            .selected
            .iter()
            .any(|id| id == "mcp_tool:docs/search"),
        "selected: {:?}; reasons: {:?}; rejected: {:?}",
        routing.selected,
        routing.reasons,
        routing.rejected
    );
    assert!(!routing.selected.iter().any(|id| id.contains("github")));

    // Fail closed: a routed server without a concrete runtime definition and a
    // configured-but-missing inventory are errors, never an empty default.
    fs::write(
        directory.path().join(".harness/mcp-inventory.json"),
        r#"{"servers":[{"name":"docs","title":"Documentation","revision":"docs-r1","tools":[{"server":"docs","tool":"search","description":"search documentation","schema_revision":"search-s1"}]}]}"#,
    )
    .expect("inventory without transport");
    let error = goal::compose(&h, &goal.id).expect_err("missing transport must fail");
    assert!(
        matches!(error, axvora_harness::error::HarnessError::Config(ref message) if message.contains("cannot be enforced")),
        "unexpected error: {error}"
    );
    fs::remove_file(directory.path().join(".harness/mcp-inventory.json"))
        .expect("remove inventory");
    let error = goal::compose(&h, &goal.id).expect_err("missing inventory must fail");
    assert!(
        matches!(error, axvora_harness::error::HarnessError::Config(ref message) if message.contains("MCP inventory")),
        "unexpected error: {error}"
    );

    // Runtime success is not verification evidence.
    let record = outcome.runtime_execution.expect("runtime record");
    let (record, _) = execution::load(&h, &record).expect("load record");
    assert_eq!(
        record.status,
        execution::ExecutionStatus::Succeeded,
        "runtime succeeded"
    );
    let snapshot = h.snapshot().expect("snapshot");
    let task = snapshot
        .tasks
        .by_requirement("REQ-A")
        .expect("task for REQ-A");
    assert_ne!(
        task.status.as_str(),
        "VERIFIED",
        "a runtime execution never verifies a task"
    );
}

#[test]
fn goal_execution_routes_to_an_agent_and_runs_the_runtime() {
    let directory = tempfile::tempdir().expect("temp dir");
    let script = support::mock_opencode(directory.path(), MockMode::Success);
    store::init(directory.path()).expect("init");
    fs::write(
        directory.path().join(".harness/requirements.toml"),
        REQUIREMENTS,
    )
    .expect("requirements");
    fs::write(directory.path().join(".harness/quality-gates.toml"), GATES).expect("gates");
    fs::write(
        directory.path().join(".harness/config.toml"),
        config(&script),
    )
    .expect("config");
    let h = store::Harness::open(directory.path()).expect("open");
    tasks::sync(&h).expect("sync");

    let goal = goal::create(
        &h,
        CreateRequest {
            title: "Routing goal".to_owned(),
            objective: "Run REQ-A".to_owned(),
            requirements: vec!["REQ-A".to_owned()],
            acceptance: Vec::new(),
            repositories: Vec::new(),
            paths: Vec::new(),
            token_limit: None,
            model_call_limit: None,
            attempt_limit: None,
            duration_limit_secs: None,
        },
    )
    .expect("goal");
    goal::activate(&h, &goal.id, "user", Some("approved")).expect("activate");

    // `agent: None` makes the goal path use the registry's routing decision.
    let outcome = goal::run_runtime(
        &h,
        &goal.id,
        RunRequest {
            agent: None,
            tokens: 100,
            calls: 1,
            timeout_secs: Some(10),
        },
    )
    .expect("goal runtime run");

    assert!(outcome.success, "mock runtime succeeds");
    assert_eq!(outcome.task_status, "IMPLEMENTED");
    let record = outcome.runtime_execution.expect("runtime record");
    let (record, cancellation) = execution::load(&h, &record).expect("load record");
    assert!(!cancellation);
    assert_eq!(
        record.agent, "builder",
        "routing selected the default agent"
    );
    assert_eq!(record.provider, "ollama");
    assert_eq!(record.model, "ollama/test:1b");
    assert!(matches!(
        record.usage,
        Usage::Reported {
            input_tokens: 1,
            output_tokens: 1,
            ..
        }
    ));
}
