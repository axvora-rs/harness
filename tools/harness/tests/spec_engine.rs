#![allow(clippy::expect_used, clippy::unwrap_used)]

//! End-to-end coverage for capability discovery and the specification engine.

use std::fs;
use std::path::Path;
use std::process::Command;

use axvora_harness::capability::{CapabilityCatalog, Version};
use axvora_harness::spec;
use axvora_harness::store;

const CAPABILITIES: &str = r#"
[[capabilities]]
id = "tenancy"
title = "Multi-tenancy"
summary = "Tenant-scoped storage and authorization."
since = "0.1.0"
tags = ["tenancy", "security"]
crates = ["axvora-tenancy"]
contracts = ["TenantScope"]

[[capabilities]]
id = "persistence"
title = "Persistence"
since = "0.2.0"
tags = ["data"]
crates = ["axvora-db"]
"#;

const GATES: &str = r#"
[[gates]]
id = "fmt"
command = ["true"]
level = "compile"

[[gates]]
id = "test"
command = ["true"]
level = "unit"
"#;

const SPEC: &str = r#"
# Business specification: Invoice management

## Goal

Tenants can issue invoices.

## Capabilities

- tenancy

## Requirement INV-001: Issue an invoice

Priority: P1
Tags: api, tenancy
Capabilities: tenancy
Gates: fmt, test
Required level: unit
Implementation: data/src/invoice.rs

### Description

Create an invoice for the active tenant.

### Acceptance

- Invoice totals are computed server-side.
- Cross-tenant access is denied.

## Requirement INV-002: List invoices

Priority: P2
Tags: api
Capabilities: persistence
Depends on: INV-001
Gates: fmt
Required level: unit
Implementation: data/src/invoice_list.rs

### Acceptance

- Only invoices for the active tenant are returned.
"#;

fn project() -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("temp dir");
    store::init(temp.path()).expect("init");
    temp
}

fn write(root: &Path, name: &str, text: &str) {
    fs::write(root.join(name), text).expect("write fixture");
}

fn cli(root: &Path, args: &[&str]) -> (i32, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_axvora-harness"))
        .args(args)
        .current_dir(root)
        .output()
        .expect("cli runs");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn catalog_selects_capabilities_by_version_and_tag() {
    let temp = project();
    write(temp.path(), ".harness/capabilities.toml", CAPABILITIES);
    let catalog = CapabilityCatalog::load(temp.path())
        .expect("load")
        .expect("catalog exists");
    let early = Version::parse("0.1.0").expect("version");
    let tag = |value: &str| vec![value.to_owned()];

    assert_eq!(catalog.resolve(early, &tag("tenancy")).len(), 1);
    assert_eq!(catalog.resolve(early, &tag("data")).len(), 0);
    assert_eq!(
        catalog
            .resolve(Version::parse("0.2.0").expect("version"), &tag("data"))
            .len(),
        1
    );
}

#[test]
fn spec_check_plan_and_apply_round_trip() {
    let temp = project();
    let root = temp.path();
    write(root, ".harness/capabilities.toml", CAPABILITIES);
    write(root, ".harness/quality-gates.toml", GATES);
    write(root, "spec.md", SPEC);

    let (code, stdout, stderr) = cli(root, &["spec", "check", "spec.md"]);
    assert_eq!(code, 0, "stdout: {stdout}\nstderr: {stderr}");

    // Planning at 0.1.0 must fail closed: INV-002 uses `persistence`, which
    // only exists from 0.2.0.
    let (code, _, stderr) = cli(
        root,
        &["--json", "spec", "plan", "spec.md", "--version", "0.1.0"],
    );
    assert_eq!(code, 2, "stderr: {stderr}");
    assert!(stderr.contains("persistence"), "stderr: {stderr}");

    let (code, stdout, stderr) = cli(
        root,
        &["--json", "spec", "plan", "spec.md", "--version", "0.2.0"],
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    let plan: serde_json::Value = serde_json::from_str(&stdout).expect("plan json");
    assert_eq!(plan["summary"]["requirements"], 2);
    assert_eq!(plan["summary"]["stages"], 2);
    assert_eq!(plan["stages"][0]["requirements"][0], "INV-001");
    assert_eq!(plan["stages"][1]["requirements"][0], "INV-002");
    assert_eq!(plan["requirements"][0]["task_id"], "T-INV-001");

    write(
        root,
        ".harness/recipes.toml",
        r#"
[[recipes]]
id = "rest-crud"
title = "REST CRUD"
capabilities = ["tenancy"]
architecture = ["Thin transport adapters."]
security = ["Scope every query by tenant."]
"#,
    );
    let (code, _, stderr) = cli(
        root,
        &[
            "spec",
            "tasks",
            "spec.md",
            "--version",
            "0.2.0",
            "--out",
            "bundles",
        ],
    );
    assert_eq!(code, 0, "stderr: {stderr}");
    let bundle = fs::read_to_string(root.join("bundles/INV-001.md")).expect("bundle");
    assert!(bundle.contains("rest-crud"), "bundle: {bundle}");
    assert!(bundle.contains("TenantScope"), "bundle: {bundle}");
    assert!(
        bundle.contains("Scope every query by tenant."),
        "bundle: {bundle}"
    );
    assert!(bundle.contains("true"), "gate command missing: {bundle}");

    let (code, stdout, stderr) = cli(root, &["spec", "apply", "spec.md"]);
    assert_eq!(code, 0, "stdout: {stdout}\nstderr: {stderr}");
    let registry = fs::read_to_string(root.join(".harness/requirements.toml")).expect("read");
    assert!(registry.contains("INV-001"));
    assert!(registry.contains("INV-002"));
    // Capabilities are stored as SemVer-stable `capability:` tags on Requirement
    // (no additive `capabilities` field on the 0.2.0 public shape).
    assert!(
        registry.contains("capability:tenancy"),
        "capabilities must survive apply: {registry}"
    );
    assert!(
        registry.contains("capability:persistence"),
        "capabilities must survive apply: {registry}"
    );

    let (code, stdout, _) = cli(root, &["spec", "apply", "spec.md"]);
    assert_eq!(code, 0, "stdout: {stdout}");
    assert!(stdout.contains("2 unchanged"), "stdout: {stdout}");

    // A changed acceptance criterion must not silently rewrite the registry.
    let weakened = SPEC.replace(
        "Cross-tenant access is denied.",
        "Cross-tenant access is best effort.",
    );
    write(root, "spec.md", &weakened);
    let (code, stdout, _) = cli(root, &["spec", "apply", "spec.md"]);
    assert_eq!(code, 4, "stdout: {stdout}");
    let registry = fs::read_to_string(root.join(".harness/requirements.toml")).expect("read");
    assert!(registry.contains("Cross-tenant access is denied."));

    let (code, stdout, stderr) = cli(root, &["spec", "apply", "spec.md", "--force"]);
    assert_eq!(code, 0, "stdout: {stdout}\nstderr: {stderr}");
    let registry = fs::read_to_string(root.join(".harness/requirements.toml")).expect("read");
    assert!(registry.contains("best effort"));
}

#[test]
fn unknown_gate_blocks_check_and_apply() {
    let temp = project();
    let root = temp.path();
    write(root, ".harness/quality-gates.toml", GATES);
    let spec = SPEC.replace("Gates: fmt\n", "Gates: missing\n");
    write(root, "spec.md", &spec);

    let (code, _, stderr) = cli(root, &["spec", "check", "spec.md"]);
    assert_ne!(code, 0);
    assert!(stderr.contains("gate-unknown") || stderr.contains("undefined quality gate"));

    let (code, _, _) = cli(root, &["spec", "apply", "spec.md"]);
    assert_ne!(code, 0);
    let registry = fs::read_to_string(root.join(".harness/requirements.toml")).expect("read");
    assert!(!registry.contains("INV-001"));
}

#[test]
fn required_tag_without_capability_is_blocked() {
    let temp = project();
    let root = temp.path();
    write(root, ".harness/capabilities.toml", CAPABILITIES);
    let (code, _, stderr) = cli(
        root,
        &[
            "capability",
            "resolve",
            "--version",
            "0.1.0",
            "--require",
            "data",
        ],
    );
    assert_eq!(code, 3, "stderr: {stderr}");
    assert!(stderr.contains("no capability provides required tags"));
}

#[test]
fn merge_is_idempotent_and_reports_conflicts() {
    let temp = project();
    let root = temp.path();
    write(root, "spec.md", SPEC);
    let parsed = spec::parse_file(&root.join("spec.md")).expect("parse");
    let incoming = parsed.to_requirements();
    let mut registry = spec::parse_file(&root.join("spec.md"))
        .expect("parse")
        .to_requirements();

    let report = spec::merge(&mut registry, &incoming, false).expect("merge");
    assert!(report.added.is_empty());
    assert_eq!(report.unchanged.len(), 2);

    let mut changed = incoming.clone();
    changed.requirements[0].title = "Different".to_owned();
    let report = spec::merge(&mut registry, &changed, false).expect("merge");
    assert_eq!(report.conflicts, ["INV-001"]);
    let report = spec::merge(&mut registry, &changed, true).expect("merge");
    assert_eq!(report.replaced, ["INV-001"]);
}
