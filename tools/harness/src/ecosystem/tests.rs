// Test code uses expect() for concise fixture setup.
#![allow(clippy::expect_used, clippy::field_reassign_with_default)]

//! Ecosystem discovery, trust-boundary, and configuration unit tests.

use std::fs;
use std::path::Path;

use super::*;

fn write_marker(root: &Path, id: &str) {
    fs::write(root.join(MARKER), format!("schema = 1\nid = \"{id}\"\n"))
        .expect("marker is writable");
}

fn open(root: &Path) -> Ecosystem {
    write_marker(root, "test-ecosystem");
    Ecosystem::open_root(root).expect("ecosystem opens")
}

#[test]
fn discovery_walks_ancestors_to_the_marker() {
    let temp = tempfile::tempdir().expect("tempdir");
    let repo = temp.path().join("repo");
    fs::create_dir_all(repo.join("sub")).expect("repo");
    write_marker(temp.path(), "axvora-test");

    let found = Ecosystem::discover_from(&repo.join("sub"), None).expect("discovered");
    assert_eq!(found.id(), "axvora-test");
    assert_eq!(found.root(), temp.path().canonicalize().expect("root"));
}

#[test]
fn discovery_without_a_marker_fails_closed() {
    let temp = tempfile::tempdir().expect("tempdir");
    assert!(Ecosystem::discover_from(temp.path(), None).is_err());
}

#[test]
fn explicit_override_must_contain_a_marker() {
    let temp = tempfile::tempdir().expect("tempdir");
    let other = temp.path().join("other");
    fs::create_dir_all(&other).expect("other");
    assert!(Ecosystem::discover_from(temp.path(), Some(&other)).is_err());
}

#[test]
fn repository_names_cannot_escape_the_root() {
    let temp = tempfile::tempdir().expect("tempdir");
    let ecosystem = open(temp.path());
    fs::create_dir_all(temp.path().join("inside")).expect("inside");

    assert!(ecosystem.repo_path("inside").is_ok());
    assert!(ecosystem.repo_path("../outside").is_err());
    assert!(ecosystem.repo_path("a/b").is_err());
}

#[cfg(unix)]
#[test]
fn a_symlinked_repository_cannot_escape_the_root() {
    let temp = tempfile::tempdir().expect("tempdir");
    let ecosystem = open(temp.path());
    let outside = tempfile::tempdir().expect("outside");
    std::os::unix::fs::symlink(outside.path(), temp.path().join("escape")).expect("symlink");

    assert!(ecosystem.repo_path("escape").is_err());
}

#[cfg(unix)]
#[test]
fn a_symlinked_marker_is_rejected() {
    let temp = tempfile::tempdir().expect("tempdir");
    let real = temp.path().join("real-marker.toml");
    fs::write(&real, "schema = 1\nid = \"x\"\n").expect("real marker");
    std::os::unix::fs::symlink(&real, temp.path().join(MARKER)).expect("symlink");

    assert!(Ecosystem::open_root(temp.path()).is_err());
}

#[test]
fn configuration_rejects_inverted_liveness_thresholds() {
    let mut config = EcoConfig::default();
    config.stale_after_secs = 10;
    config.offline_after_secs = 5;
    assert!(config.validate().is_err());

    config.offline_after_secs = 10;
    assert!(config.validate().is_ok());
}
