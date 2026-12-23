#![allow(clippy::expect_used, clippy::unwrap_used)]
#![cfg(feature = "mcp")]

//! Cross-agent dogfooding over the real MCP stdio server: two agent
//! identities (OpenCode then Codex) share one project, one goal, task leases,
//! verification evidence, and a handoff without duplicate execution.

use std::io::Cursor;
use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};

use axvora_harness::goal::{self, CreateRequest};
use axvora_harness::model::HarnessConfigFile;
use axvora_harness::store::{self, Harness};
use axvora_harness::tasks;

fn project() -> (tempfile::TempDir, Harness, String) {
    let directory = tempfile::tempdir().expect("tempdir");
    store::init(directory.path()).expect("init");
    // mcp_tools is additive on HarnessConfigFile (0.2.1); the reduced public
    // HarnessConfig shape from 0.2.0 does not expose it.
    let config_path = directory.path().join(".harness/config.toml");
    let text = std::fs::read_to_string(&config_path).expect("read config");
    let mut config: HarnessConfigFile = toml::from_str(&text).expect("parse config");
    config.mcp_tools.allow = [
        "axvora_goal_lease",
        "axvora_goal_checkpoint",
        "axvora_goal_recover",
        "axvora_task_next",
        "axvora_task_complete",
        "axvora_task_release",
        "axvora_task_review",
        "axvora_verify",
    ]
    .map(str::to_owned)
    .to_vec();
    std::fs::write(
        &config_path,
        toml::to_string_pretty(&config).expect("serialize config"),
    )
    .expect("grant test tools");
    std::fs::create_dir_all(directory.path().join("src")).expect("src");
    std::fs::write(
        directory.path().join("src/lib.rs"),
        "pub fn shared() -> u32 { 1 }\n",
    )
    .expect("lib");
    std::fs::write(
        directory.path().join(".harness/requirements.toml"),
        concat!(
            "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nacceptance = [\"a works\"]\n",
            "implementation = [\"src/lib.rs\"]\ngates = [\"ok\"]\nrequired_level = \"unit\"\n",
            "[[requirements]]\nid = \"B\"\ntitle = \"B\"\nacceptance = [\"b works\"]\n",
            "implementation = [\"src/lib.rs\"]\ngates = [\"ok\"]\nrequired_level = \"unit\"\n",
        ),
    )
    .expect("requirements");
    std::fs::write(
        directory.path().join(".harness/quality-gates.toml"),
        "[[gates]]\nid = \"ok\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n",
    )
    .expect("gates");
    let harness = Harness::open(directory.path()).expect("open");
    tasks::sync(&harness).expect("sync");
    let goal = goal::create(
        &harness,
        CreateRequest {
            title: "Cross-agent dogfood".to_owned(),
            objective: "Share one goal between OpenCode and Codex".to_owned(),
            requirements: vec!["A".to_owned(), "B".to_owned()],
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
    goal::activate(&harness, &goal.id, "human", Some("dogfood")).expect("activate");
    let id = goal.id;
    (directory, harness, id)
}

fn mcp(root: &Path, agent: &str, calls: &[(&str, Value)]) -> Vec<Value> {
    let mut input = String::from(
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}"#,
    );
    input.push('\n');
    for (index, (name, arguments)) in calls.iter().enumerate() {
        input.push_str(
            &json!({
                "jsonrpc": "2.0",
                "id": index + 1,
                "method": "tools/call",
                "params": { "name": name, "arguments": arguments },
            })
            .to_string(),
        );
        input.push('\n');
    }
    // Named identities are supplied by the trusted test host, never by MCP input.
    let mut output = Vec::new();
    axvora_harness::mcp_server::serve_stdio(
        root,
        Some(agent),
        axvora_harness::mcp_server::manifest(),
        Cursor::new(input),
        &mut output,
    )
    .expect("serve");
    let mut responses: Vec<(u64, Value)> = String::from_utf8_lossy(&output)
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("json line"))
        .filter_map(|response| {
            let id = response.get("id")?.as_u64()?;
            (id > 0).then_some((id, response))
        })
        .collect();
    responses.sort_by_key(|(id, _)| *id);
    responses
        .into_iter()
        .map(|(_, response)| response["result"]["structuredContent"].clone())
        .collect()
}

#[test]
fn mcp_cli_cannot_claim_a_named_identity() {
    let (directory, _harness, _goal) = project();
    let before = std::fs::read(directory.path().join(".harness/state.json")).expect("state");
    let result = Command::new(env!("CARGO_BIN_EXE_axvora-harness"))
        .arg("--root")
        .arg(directory.path())
        .args(["--agent", "opencode", "mcp", "serve"])
        .output()
        .expect("run");
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("remove --agent"));
    assert_eq!(
        before,
        std::fs::read(directory.path().join(".harness/state.json")).expect("state")
    );
}

#[test]
fn opencode_then_codex_share_one_goal_without_duplicate_execution() {
    let (directory, _harness, goal_id) = project();
    let root = directory.path();

    let first = mcp(
        root,
        "opencode",
        &[
            ("axvora_workspace", json!({})),
            ("axvora_goal_next", json!({ "id": goal_id })),
            ("axvora_task_next", json!({})),
            ("axvora_goal_next", json!({ "id": goal_id })),
            ("axvora_goal_lease", json!({ "id": goal_id })),
        ],
    );
    assert_eq!(first[0]["goals"][0]["id"], goal_id);
    let claimed_by_opencode = first[2]["task"].as_str().expect("claimed").to_owned();
    assert!(first[3]["ready_task"]["id"] != claimed_by_opencode.as_str());
    assert_eq!(first[4]["action"], "acquire");
    let checkpoint = mcp(
        root,
        "opencode",
        &[(
            "axvora_goal_checkpoint",
            json!({
                "id": goal_id, "epoch": first[4]["epoch"], "summary": "opencode claimed first task"
            }),
        )],
    );
    assert_eq!(checkpoint[0]["summary"], "opencode claimed first task");

    let spoof = mcp(
        root,
        "codex",
        &[
            (
                "axvora_task_complete",
                json!({ "task": claimed_by_opencode, "epoch": first[2]["epoch"] }),
            ),
            (
                "axvora_task_release",
                json!({ "task": claimed_by_opencode, "epoch": first[2]["epoch"] }),
            ),
            (
                "axvora_goal_checkpoint",
                json!({ "id": goal_id, "epoch": first[4]["epoch"], "summary": "spoof" }),
            ),
        ],
    );
    assert!(
        spoof[0]["error"]
            .as_str()
            .is_some_and(|error| error.contains("another session")),
        "{}",
        spoof[0]
    );
    assert!(
        spoof[1]["error"]
            .as_str()
            .is_some_and(|error| error.contains("another session")),
        "{}",
        spoof[1]
    );
    assert!(spoof[2]["error"].is_string(), "{}", spoof[2]);

    let implemented = mcp(
        root,
        "opencode",
        &[
            (
                "axvora_task_complete",
                json!({ "task": claimed_by_opencode, "epoch": first[2]["epoch"] }),
            ),
            (
                "axvora_task_review",
                json!({ "task": claimed_by_opencode, "pass": true, "reviewer": "opencode" }),
            ),
            (
                "axvora_task_review",
                json!({ "task": claimed_by_opencode, "pass": true }),
            ),
        ],
    );
    assert_eq!(
        implemented[0]["status"], "IMPLEMENTED",
        "{}",
        implemented[0]
    );
    assert!(implemented[1]["error"].is_string(), "{}", implemented[1]);
    assert!(
        implemented[2]["error"]
            .as_str()
            .is_some_and(|error| error.contains("different session")),
        "{}",
        implemented[2]
    );
    let verified = mcp(
        root,
        "codex",
        &[
            (
                "axvora_task_review",
                json!({ "task": claimed_by_opencode, "pass": true }),
            ),
            (
                "axvora_verify",
                json!({ "task": claimed_by_opencode, "dry_run": false }),
            ),
            (
                "axvora_evidence_list",
                json!({ "task": claimed_by_opencode }),
            ),
        ],
    );
    assert_eq!(verified[0]["status"], "VERIFYING", "{}", verified[0]);
    assert_eq!(verified[1]["status"], "VERIFIED", "{}", verified[1]);
    assert_eq!(verified[1]["dry_run"], false, "{}", verified[1]);
    assert_eq!(
        verified[2]["evidence"].as_array().map(Vec::len),
        Some(1),
        "{}",
        verified[2]
    );

    let second = mcp(
        root,
        "codex",
        &[
            ("axvora_workspace", json!({})),
            ("axvora_goal_recover", json!({ "id": goal_id })),
            ("axvora_goal_next", json!({ "id": goal_id })),
            ("axvora_goal_lease", json!({ "id": goal_id })),
            ("axvora_task_next", json!({ "task": claimed_by_opencode })),
            ("axvora_task_next", json!({})),
            (
                "axvora_evidence_list",
                json!({ "task": claimed_by_opencode }),
            ),
            ("axvora_handoff", json!({})),
        ],
    );
    assert_eq!(second[0]["goals"][0]["id"], goal_id);
    assert_eq!(second[1]["goal"]["id"], goal_id);
    assert_eq!(
        second[1]["goal"]["lease_owner"], first[4]["session"],
        "goal lease must survive the first session: {}",
        second[1]["goal"]
    );
    assert_eq!(
        second[1]["goal"]["latest_checkpoint"]["summary"],
        "opencode claimed first task"
    );
    assert!(second[2]["ready_task"]["id"] != claimed_by_opencode.as_str());
    // One continuation authority: the peer session already holds the lease.
    assert!(
        second[3]["error"]
            .as_str()
            .is_some_and(|error| error.contains("leased by session")),
        "{}",
        second[3]
    );
    // The verified task cannot be re-claimed by a second agent.
    assert!(second[4]["error"].is_string(), "{}", second[4]);
    let claimed_by_codex = second[5]["task"].as_str().expect("claimed").to_owned();
    assert_ne!(claimed_by_codex, claimed_by_opencode);
    let evidence = second[6]["evidence"].as_array().expect("evidence");
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0]["gate"], "ok");
    assert!(
        second[7]["text"]
            .as_str()
            .expect("handoff")
            .contains(&goal_id)
    );

    let integrated = mcp(
        root,
        "codex",
        &[
            (
                "axvora_task_context",
                json!({ "task": claimed_by_codex, "profile": "minimal" }),
            ),
            ("axvora_learn_recall", json!({ "text": "shared goal" })),
            ("axvora_collab_status", json!({})),
            ("axvora_collab_inbox", json!({})),
        ],
    );
    assert_eq!(integrated[0]["task"], claimed_by_codex);
    assert!(integrated[0]["estimated_tokens"].is_number());
    let content = integrated[0]["content"].as_str().expect("context content");
    assert!(content.contains('\n'));
    assert_eq!(
        integrated[0]["estimated_tokens"].as_u64(),
        Some(axvora_harness::context::estimate_tokens(content) as u64)
    );
    assert!(integrated[1]["results"].is_array());
    assert_eq!(integrated[2]["identity"]["agent"], "codex");
    assert!(integrated[3].is_array());

    let refused = mcp(
        root,
        "codex",
        &[(
            "axvora_verify",
            json!({ "task": claimed_by_codex, "dry_run": false }),
        )],
    );
    assert!(
        refused[0]["error"]
            .as_str()
            .is_some_and(|error| error.contains("VERIFYING")),
        "{}",
        refused[0]
    );
}

#[test]
fn concurrent_agents_never_claim_the_same_task() {
    let (directory, _harness, _goal) = project();
    let root = directory.path().to_path_buf();
    let spawn = |agent: &'static str| {
        let root = root.clone();
        std::thread::spawn(move || mcp(&root, agent, &[("axvora_task_next", json!({}))]))
    };
    let first = spawn("opencode");
    let second = spawn("codex");
    let first = first.join().expect("first");
    let second = second.join().expect("second");
    let first = first[0]["task"].as_str().expect("first task");
    let second = second[0]["task"].as_str().expect("second task");
    assert_ne!(first, second);
}
