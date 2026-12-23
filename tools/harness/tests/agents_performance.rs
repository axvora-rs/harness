//! Manual micro-measurements for the agent routing layer.
//!
//! Run with `cargo test --test agents_performance -- --ignored --nocapture`.
//! These print observations; they assert nothing about wall-clock speed so a
//! loaded machine cannot turn a measurement into a flaky failure.

use std::{hint::black_box, path::Path, time::Instant};

use axvora_harness::agents::{AgentRegistry, RouteRequest, resolve};

fn config() -> axvora_harness::model::HarnessConfigFile {
    let mut text = String::from(
        r#"
[runtimes.opencode]
kind = "opencode"
local_providers = ["ollama"]
external_providers = ["opencode"]

[routing]
default_agent = "agent-0"
max_external_classification = "public"
"#,
    );
    for index in 0..10 {
        text.push_str(&format!(
            "\n[models.model-{index}]\nmodel = \"ollama/model-{index}:latest\"\ncontext_tokens = 32768\nmax_output_tokens = 4096\npriority = {index}\n"
        ));
        text.push_str(&format!(
            "\n[agents.agent-{index}]\nruntime = \"opencode\"\nmodel = \"model-{index}\"\npriority = {index}\n"
        ));
    }
    toml::from_str(&text).unwrap_or_else(|error| panic!("config fixture: {error}"))
}

fn discovery() -> axvora_harness::agents::DiscoveryReport {
    let mut report = axvora_harness::agents::DiscoveryReport::default();
    report
        .runtimes
        .push(axvora_harness::agents::RuntimeInventory {
            id: axvora_harness::agents::RuntimeId::new("opencode")
                .unwrap_or_else(|error| panic!("{error}")),
            kind: "opencode".to_owned(),
            binary: "opencode".into(),
            health: axvora_harness::agents::RuntimeHealth::Available {
                version: Some("bench".to_owned()),
            },
            version: Some("bench".to_owned()),
            models: (0..100)
                .map(|index| {
                    axvora_harness::agents::ModelId::new(format!("opencode/model-{index}"))
                        .unwrap_or_else(|error| panic!("{error}"))
                })
                .collect(),
            agents: Vec::new(),
            models_observed: true,
            agents_observed: true,
        });
    report
}

#[test]
#[ignore = "manual performance measurement"]
fn routing_and_registry_latency() {
    let root = Path::new(".");
    let registry = AgentRegistry::from_parts(root, config(), discovery());
    let request = RouteRequest {
        task_kind: None,
        data_classification: axvora_harness::agents::DataClassification::Public,
        required: [axvora_harness::contracts::Capability::StructuredEvents]
            .into_iter()
            .collect(),
        ..RouteRequest::default()
    };

    let iterations = 10_000_u32;
    let started = Instant::now();
    for _ in 0..iterations {
        black_box(resolve(&registry, black_box(&request)));
    }
    let routing = started.elapsed();
    println!(
        "routing: {:.2} us/op over {iterations} iterations (10 agents, 100 discovered models)",
        routing.as_secs_f64() * 1_000_000.0 / f64::from(iterations)
    );

    let builds = 1_000_u32;
    let started = Instant::now();
    for _ in 0..builds {
        black_box(AgentRegistry::from_parts(root, config(), discovery()));
    }
    let registry_build = started.elapsed();
    println!(
        "registry merge+validate: {:.1} us/op over {builds} iterations",
        registry_build.as_secs_f64() * 1_000_000.0 / f64::from(builds)
    );
}

mod support;

#[test]
#[ignore = "manual performance measurement"]
fn execution_supervision_and_storage_growth() {
    use std::path::PathBuf;

    use axvora_harness::{
        agents::{RunOptions, execution},
        store::Harness,
    };

    fn directory_size(path: &std::path::Path) -> u64 {
        let Ok(entries) = std::fs::read_dir(path) else {
            return 0;
        };
        entries
            .filter_map(Result::ok)
            .map(|entry| match entry.file_type() {
                Ok(kind) if kind.is_dir() => directory_size(&entry.path()),
                Ok(_) => entry.metadata().map(|metadata| metadata.len()).unwrap_or(0),
                Err(_) => 0,
            })
            .sum()
    }

    let directory = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
    let script = support::mock_opencode(directory.path(), support::MockMode::Success);
    let config = format!(
        r#"
[execution]
max_concurrent_agents = 1

[runtimes.opencode]
kind = "opencode"
binary = "{}"
local_providers = ["ollama"]

[models.local]
model = "ollama/test:1b"

[agents.builder]
runtime = "opencode"
model = "local"

[routing]
default_agent = "builder"
default_data_classification = "restricted"
"#,
        script.display()
    );
    axvora_harness::store::init(directory.path()).unwrap_or_else(|error| panic!("{error}"));
    std::fs::write(directory.path().join(".harness/config.toml"), config)
        .unwrap_or_else(|error| panic!("{error}"));
    let harness = Harness::open(directory.path()).unwrap_or_else(|error| panic!("{error}"));
    let records: PathBuf = execution::executions_dir(&harness);
    let before = directory_size(&records);

    let runs = 20_u32;
    let started = Instant::now();
    for _ in 0..runs {
        execution::run(
            &harness,
            RunOptions {
                prompt: Some("measure".to_owned()),
                ..RunOptions::default()
            },
        )
        .unwrap_or_else(|error| panic!("{error}"));
    }
    let elapsed = started.elapsed();
    let growth = directory_size(&records).saturating_sub(before);
    println!(
        "execution supervision: {:.1} ms/op over {runs} mock runs (spawn, lock, record write)",
        elapsed.as_secs_f64() * 1000.0 / f64::from(runs)
    );
    println!(
        "storage growth: {} bytes/record ({} bytes over {runs} runs)",
        growth / u64::from(runs),
        growth
    );
}
