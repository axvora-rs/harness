#![allow(clippy::expect_used)]

//! Topology validation tests.

use crate::graph::IssueSeverity;
use crate::topology::{TopologyFile, check};

fn topology(toml_text: &str) -> TopologyFile {
    toml::from_str(toml_text).expect("topology")
}

fn errors(report: &crate::topology::TopologyReport) -> Vec<&str> {
    report
        .issues
        .iter()
        .filter(|issue| issue.severity == IssueSeverity::Error)
        .map(|issue| issue.code)
        .collect()
}

const VALID: &str = r#"
schema = 1
name = "invoice"
deployment = "modular_monolith"

[[services]]
id = "app"
deployment = "modular"

[[modules]]
id = "billing-domain"
layer = "domain"
service = "app"
owns = ["invoice"]

[[modules]]
id = "billing-app"
layer = "application"
service = "app"
depends_on = ["billing-domain"]

[[modules]]
id = "billing-pg"
layer = "adapter"
service = "app"

[[contracts]]
id = "InvoiceRepo"
owner = "billing-app"
consumers = ["billing-pg"]
transport = "in_process"

[[adapters]]
id = "postgres"
module = "billing-pg"
provider = "postgres"
implements = ["InvoiceRepo"]
"#;

#[test]
fn valid_topology_has_no_errors() {
    let report = check(&topology(VALID));
    assert!(!report.failed(), "issues: {:?}", report.issues);
    assert_eq!(report.modules, 3);
}

#[test]
fn domain_must_not_depend_on_adapter() {
    let broken = VALID.to_owned()
        + r#"
[[modules]]
id = "rogue-domain"
layer = "domain"
service = "app"
depends_on = ["billing-pg"]
"#;
    let report = check(&topology(&broken));
    assert!(errors(&report).contains(&"layer-violation"));
}

#[test]
fn in_process_contract_cannot_cross_services() {
    let broken = VALID.to_owned()
        + r#"
[[services]]
id = "worker"
deployment = "modular"

[[modules]]
id = "worker-app"
layer = "application"
service = "worker"
"#;
    let broken = broken.replace(
        "consumers = [\"billing-pg\"]",
        "consumers = [\"billing-pg\", \"worker-app\"]",
    );
    let report = check(&topology(&broken));
    assert!(errors(&report).contains(&"contract-hidden-network"));
}

#[test]
fn data_ownership_is_exclusive() {
    let broken = VALID.to_owned()
        + r#"
[[modules]]
id = "reporting"
layer = "domain"
service = "app"
owns = ["invoice"]
"#;
    let report = check(&topology(&broken));
    assert!(errors(&report).contains(&"ownership-conflict"));
}

#[test]
fn module_cycles_are_rejected() {
    let broken = VALID.to_owned()
        + r#"
[[modules]]
id = "cycle-a"
layer = "application"
service = "app"
depends_on = ["cycle-b"]

[[modules]]
id = "cycle-b"
layer = "application"
service = "app"
depends_on = ["cycle-a"]
"#;
    let report = check(&topology(&broken));
    assert!(errors(&report).contains(&"module-cycle"));
}

#[test]
fn adapters_must_implement_declared_contracts() {
    let broken = VALID.replace("implements = [\"InvoiceRepo\"]", "implements = [\"Ghost\"]");
    let report = check(&topology(&broken));
    assert!(errors(&report).contains(&"adapter-unknown-contract"));
}

#[test]
fn deployment_shape_must_match_services() {
    let broken = VALID.replace("deployment = \"modular\"", "deployment = \"independent\"");
    let report = check(&topology(&broken));
    assert!(errors(&report).contains(&"deployment-mismatch"));
}

#[test]
fn modules_must_reference_declared_services() {
    let broken = VALID.replace("service = \"app\"\nowns", "service = \"ghost\"\nowns");
    let report = check(&topology(&broken));
    assert!(errors(&report).contains(&"service-unknown"));
}
