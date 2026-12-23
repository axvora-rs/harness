#![allow(clippy::expect_used)]

//! End-to-end recipe validation and rendering.

use std::fs;
use std::path::Path;
use std::process::Command;

use axvora_harness::store;

const CAPABILITIES: &str = r#"
[[capabilities]]
id = "tenancy"
title = "Multi-tenancy"
since = "0.1.0"
tags = ["tenancy"]
crates = ["axvora-tenancy"]
contracts = ["TenantId"]
"#;

const GATES: &str = r#"
[[gates]]
id = "fmt"
command = ["true"]
level = "compile"
"#;

const RECIPES: &str = r#"
[[recipes]]
id = "rest-crud"
title = "REST CRUD"
since = "0.1.0"
capabilities = ["tenancy"]
gates = ["fmt"]
architecture = ["domain/application/infrastructure separation"]
security = ["tenant-scoped access"]
config = ["AXVORA_TENANT_MODE"]
template_dir = "recipes/rest-crud"
acceptance = ["cargo test"]
"#;

fn project() -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("temp");
    store::init(temp.path()).expect("init");
    fs::write(temp.path().join(".harness/capabilities.toml"), CAPABILITIES).expect("caps");
    fs::write(temp.path().join(".harness/quality-gates.toml"), GATES).expect("gates");
    fs::write(temp.path().join(".harness/recipes.toml"), RECIPES).expect("recipes");
    fs::create_dir_all(temp.path().join("recipes/rest-crud/src")).expect("template dir");
    fs::write(
        temp.path().join("recipes/rest-crud/src/lib.rs"),
        "// {{ recipe.title }}\npub use {{ capability.tenancy.crate }} as tenancy;\n",
    )
    .expect("template");
    temp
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
fn check_then_render_is_safe_and_idempotent() {
    let temp = project();
    let root = temp.path();

    let (code, stdout, stderr) = cli(root, &["recipe", "check"]);
    assert_eq!(code, 0, "stdout: {stdout}\nstderr: {stderr}");

    let (code, stdout, stderr) = cli(
        root,
        &["recipe", "render", "rest-crud", "--into", "generated"],
    );
    assert_eq!(code, 0, "stdout: {stdout}\nstderr: {stderr}");
    let rendered = fs::read_to_string(root.join("generated/src/lib.rs")).expect("rendered");
    assert!(rendered.contains("REST CRUD"));
    assert!(rendered.contains("axvora-tenancy"));

    let (code, _, _) = cli(
        root,
        &["recipe", "render", "rest-crud", "--into", "generated"],
    );
    assert_eq!(code, 4, "existing files must be refused without --force");

    let (code, _, stderr) = cli(
        root,
        &[
            "recipe",
            "render",
            "rest-crud",
            "--into",
            "generated",
            "--force",
        ],
    );
    assert_eq!(code, 0, "stderr: {stderr}");
}

#[test]
fn unknown_template_variable_writes_nothing() {
    let temp = project();
    let root = temp.path();
    fs::write(
        root.join("recipes/rest-crud/src/lib.rs"),
        "// {{ missing.variable }}\n",
    )
    .expect("template");

    let (code, _, stderr) = cli(root, &["recipe", "render", "rest-crud", "--into", "bad"]);
    assert_eq!(code, 2, "stderr: {stderr}");
    assert!(stderr.contains("missing.variable"));
    assert!(!root.join("bad").exists());
}

#[test]
fn unavailable_capability_fails_version_check() {
    let temp = project();
    let root = temp.path();
    let (code, stdout, stderr) = cli(root, &["recipe", "check", "--version", "0.0.1"]);
    assert_eq!(code, 2, "stderr: {stderr}");
    assert!(
        stdout.contains("not available") || stderr.contains("not available"),
        "stdout: {stdout}\nstderr: {stderr}"
    );
}
