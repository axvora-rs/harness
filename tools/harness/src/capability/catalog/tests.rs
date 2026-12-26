#![allow(clippy::expect_used)]

use super::{CapabilitiesFile, CapabilityCatalog, IssueSeverity, Version};

fn catalog(toml_text: &str) -> CapabilityCatalog {
    let file: CapabilitiesFile = toml::from_str(toml_text).expect("valid catalog");
    CapabilityCatalog::new(file)
}

#[test]
fn resolves_by_version_window_and_tag() {
    let catalog = catalog(
        r#"
            [[capabilities]]
            id = "tenancy"
            title = "Multi-tenancy"
            since = "0.1.0"
            tags = ["tenancy", "security"]

            [[capabilities]]
            id = "legacy-auth"
            title = "Legacy auth"
            since = "0.1.0"
            until = "0.3.0"
            tags = ["auth"]

            [[capabilities]]
            id = "future-queue"
            title = "Queue"
            since = "0.5.0"
            tags = ["messaging"]
            "#,
    );
    let tag = |value: &str| vec![value.to_owned()];
    assert_eq!(
        catalog
            .resolve(Version::parse("0.2.0").expect("version"), &tag("tenancy"))
            .len(),
        1
    );
    assert_eq!(
        catalog
            .resolve(Version::parse("0.3.0").expect("version"), &tag("auth"))
            .len(),
        0
    );
    assert_eq!(
        catalog
            .resolve(Version::parse("0.4.0").expect("version"), &tag("messaging"))
            .len(),
        0
    );
}

#[test]
fn planned_capabilities_are_never_resolved() {
    let catalog = catalog(
        r#"
            [[capabilities]]
            id = "sandbox"
            title = "Sandbox"
            status = "planned"
            since = "0.1.0"
            tags = ["security"]
            "#,
    );
    assert!(
        catalog
            .resolve(Version::parse("9.9.9").expect("version"), &[])
            .is_empty()
    );
}

#[test]
fn resolution_includes_available_dependencies_and_rejects_missing_ones() {
    let catalog = catalog(
        r#"
            [[capabilities]]
            id = "tenancy"
            title = "Tenant isolation"
            since = "0.1.0"
            tags = ["tenancy"]
            crates = ["axvora-tenancy"]

            [[capabilities]]
            id = "authorization"
            title = "Authorization"
            since = "0.1.0"
            tags = ["auth"]
            crates = ["axvora-authz"]
            dependencies = ["tenancy"]

            [[capabilities]]
            id = "orphan"
            title = "Orphan capability"
            since = "0.1.0"
            tags = ["orphan"]
            crates = ["axvora-core"]
            dependencies = ["missing"]
            "#,
    );
    let version = Version::parse("0.2.0").expect("valid version");
    let ids = catalog
        .resolve(version, &["auth".to_owned()])
        .into_iter()
        .map(|capability| capability.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids, ["authorization", "tenancy"]);
    let exact_ids = catalog
        .resolve_id(version, "authorization")
        .into_iter()
        .map(|capability| capability.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(exact_ids, ["authorization", "tenancy"]);
    assert!(catalog.resolve(version, &["orphan".to_owned()]).is_empty());
    assert!(catalog.validate().iter().any(|issue| {
        issue.severity == IssueSeverity::Error
            && issue.message.contains("unknown capability dependency")
    }));
}

#[test]
fn validation_reports_capability_dependency_cycles() {
    let catalog = catalog(
        r#"
            [[capabilities]]
            id = "a"
            title = "A"
            tags = ["a"]
            crates = ["axvora-core"]
            dependencies = ["b"]

            [[capabilities]]
            id = "b"
            title = "B"
            tags = ["b"]
            crates = ["axvora-core"]
            dependencies = ["a"]
            "#,
    );
    assert!(catalog.validate().iter().any(|issue| {
        issue.severity == IssueSeverity::Error && issue.message.contains("dependency cycle")
    }));
}

#[test]
fn validation_rejects_malformed_and_duplicate_configuration_keys() {
    let catalog = catalog(
        r#"
        [[capabilities]]
        id = "configured"
        title = "Configured capability"
        since = "0.1.0"
        crates = ["axvora-core"]
        config = ["AXVORA_REGION", "bad-key", "AXVORA_REGION"]
        "#,
    );
    let errors = catalog.validate();
    assert!(
        errors
            .iter()
            .any(|issue| issue.message.contains("UPPER_SNAKE_CASE"))
    );
    assert!(
        errors
            .iter()
            .any(|issue| issue.message.contains("duplicated"))
    );
}

#[test]
fn validation_reports_duplicates_and_inverted_windows() {
    let catalog = catalog(
        r#"
            [[capabilities]]
            id = "dup"
            title = "One"
            since = "0.2.0"
            until = "0.1.0"
            tags = ["a"]
            crates = ["axvora-core"]

            [[capabilities]]
            id = "dup"
            title = "Two"
            since = "0.1.0"
            tags = ["b"]
            crates = ["axvora-core"]
            "#,
    );
    let issues = catalog.validate();
    assert!(
        issues
            .iter()
            .any(|issue| issue.severity == IssueSeverity::Error
                && issue.message.contains("duplicate"))
    );
    assert!(
        issues
            .iter()
            .any(|issue| issue.severity == IssueSeverity::Error
                && issue.message.contains("greater than since"))
    );
}
