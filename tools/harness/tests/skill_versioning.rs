#![allow(clippy::expect_used)]

//! Version- and capability-aware skill routing.

use std::fs;

use axvora_harness::capability::Version;
use axvora_harness::context::{SkillCatalog, load_config};
use axvora_harness::model::RequirementsFile;

fn requirement() -> axvora_harness::model::Requirement {
    let file: RequirementsFile = toml::from_str(
        "[[requirements]]\nid = \"INV-001\"\ntitle = \"Issue invoice\"\ntags = [\"api\"]\n",
    )
    .expect("requirement");
    file.requirements
        .into_iter()
        .next()
        .expect("one requirement")
}

fn catalog(root: &std::path::Path) -> SkillCatalog {
    let skill = root.join(".agents/skills/tenancy-guide");
    fs::create_dir_all(&skill).expect("skill dir");
    fs::write(
        skill.join("SKILL.md"),
        "---\nname: tenancy-guide\ndescription: Tenant isolation.\ncapabilities: tenancy\nsince: 0.2.0\nuntil: 0.4.0\n---\n# Tenancy guide\n",
    )
    .expect("skill");
    let config = load_config(root).expect("config");
    SkillCatalog::load(root, &config.skills).expect("catalog")
}

#[test]
fn capability_routing_respects_version_window() {
    let temp = tempfile::tempdir().expect("temp");
    let catalog = catalog(temp.path());
    let requirement = requirement();
    let capabilities = vec!["tenancy".to_owned()];
    let version = |raw: &str| Some(Version::parse(raw).expect("version"));

    assert!(
        catalog
            .route_for_task(&requirement, &capabilities, version("0.1.0"), 3)
            .is_empty()
    );
    assert_eq!(
        catalog
            .route_for_task(&requirement, &capabilities, version("0.2.0"), 3)
            .len(),
        1
    );
    assert!(
        catalog
            .route_for_task(&requirement, &capabilities, version("0.4.0"), 3)
            .is_empty()
    );
    // No version means no version filter.
    assert_eq!(
        catalog
            .route_for_task(&requirement, &capabilities, None, 3)
            .len(),
        1
    );
}

#[test]
fn tag_routing_still_works_without_capabilities() {
    let temp = tempfile::tempdir().expect("temp");
    let catalog = catalog(temp.path());
    let requirement = requirement();
    // The skill id contains "tenancy", so the requirement tag "tenancy"
    // matches even without a capability list.
    let file: RequirementsFile =
        toml::from_str("[[requirements]]\nid = \"A\"\ntitle = \"A\"\ntags = [\"tenancy\"]\n")
            .expect("requirement");
    let tagged = &file.requirements[0];
    assert_eq!(
        catalog
            .route_for_task(tagged, &[], Some(Version::parse("0.2.0").expect("v")), 3)
            .len(),
        1
    );
    assert!(catalog.route_for_requirement(&requirement, 3).is_empty());
}
