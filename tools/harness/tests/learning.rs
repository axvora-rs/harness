//! End-to-end continuous-learning loop: observe, extract, validate, approve,
//! apply, curate, roll back.

use std::error::Error;

use axvora_harness::learning::artifact::{
    Actor, ArtifactKind, ArtifactValidation, Effectiveness, KnowledgeArtifact, Provenance,
    SkillAction, SkillProposal,
};
use axvora_harness::learning::experience::ExperienceInput;
use axvora_harness::learning::model::{ExperienceKind, LifecycleState, Scope};
use axvora_harness::learning::record::{Applicability, Experience, ValidationSummary};
use axvora_harness::learning::reflect::{
    CandidateArtifact, ExtractionEnvelope, extract_from_envelope,
};
use axvora_harness::learning::{self, retrieval};
use axvora_harness::model::{EvidenceRecord, EvidenceStatus, Fingerprint};
use axvora_harness::store::{self, Harness};
use axvora_harness::tasks;
use tempfile::TempDir;

type TestResult = Result<(), Box<dyn Error>>;

fn harness() -> Result<(TempDir, Harness), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    let h = Harness::open(temp.path())?;
    Ok((temp, h))
}

fn evidence(h: &Harness, id: &str, gate: &str, task: &str, digest: &str) -> TestResult {
    let now = store::now_rfc3339();
    let record = EvidenceRecord {
        schema: 1,
        id: id.to_owned(),
        requirement: "A".to_owned(),
        task: task.to_owned(),
        gate: gate.to_owned(),
        scope: Default::default(),
        level: Default::default(),
        command: vec!["true".to_owned()],
        exit_code: Some(0),
        status: EvidenceStatus::Pass,
        started_at: now.clone(),
        finished_at: now,
        duration_ms: 0,
        tool_versions: Default::default(),
        fingerprint: Fingerprint {
            digest: digest.to_owned(),
            ..Fingerprint::default()
        },
        summary: Default::default(),
        artifacts: Vec::new(),
        limitations: Vec::new(),
        output_tail: String::new(),
    };
    axvora_harness::evidence::save(h, &record)?;
    Ok(())
}

const SKILL_MD: &str = "---\nname: axvora-retry\ndescription: Retry AXVORA calls with bounded backoff\n---\n\n# AXVORA retry\n\nRetry only idempotent calls.\n";

fn skill_artifact(id: &str, scope: Scope, state: LifecycleState) -> KnowledgeArtifact {
    KnowledgeArtifact {
        schema: 1,
        id: id.to_owned(),
        kind: ArtifactKind::Skill,
        title: "Retry idempotent AXVORA calls".to_owned(),
        summary: "bounded retry".to_owned(),
        content: "Retry only idempotent calls.".to_owned(),
        provenance: Provenance {
            experience_ids: vec!["EXP-1".to_owned()],
            source_task: "T-A".to_owned(),
            repository_revision: "abc123".to_owned(),
            axvora_version: "1.2.0".to_owned(),
            evidence_ids: vec!["EV-1".to_owned()],
            created_by: Actor::Agent,
            origin: None,
            license: None,
        },
        applicability: Applicability {
            axvora_versions: vec!["1.2".to_owned()],
            tags: vec!["http".to_owned()],
            ..Applicability::default()
        },
        scope,
        state,
        revision: 1,
        created_at: "2026-01-01T00:00:00Z".to_owned(),
        updated_at: "2026-01-01T00:00:00Z".to_owned(),
        supersedes: Vec::new(),
        superseded_by: None,
        validation: ArtifactValidation::default(),
        approval: None,
        effectiveness: Effectiveness::default(),
        quarantine: None,
        revalidate_after: None,
        expires_at: None,
        fingerprint: id.to_owned(),
        skill: Some(SkillProposal {
            target: "axvora-retry".to_owned(),
            action: SkillAction::AppendSection,
            section: Some("Retry policy".to_owned()),
            content: "Retry only idempotent calls.".to_owned(),
        }),
        recipe: None,
    }
}

fn seeded_experience(scope: Scope) -> Experience {
    Experience {
        schema: 1,
        id: "EXP-1".to_owned(),
        kind: ExperienceKind::IntegrationPattern,
        created_at: "2026-01-01T00:00:00Z".to_owned(),
        source_task: "T-A".to_owned(),
        session: None,
        repository_revision: "abc123".to_owned(),
        axvora_version: "1.2.0".to_owned(),
        scope,
        applicability: Applicability::default(),
        business_requirement: None,
        summary: "verified retry pattern".to_owned(),
        selected_capabilities: vec!["http".to_owned()],
        implementation: Default::default(),
        evidence_ids: vec!["EV-1".to_owned()],
        validation: Default::default(),
        state: LifecycleState::Observed,
        fingerprint: "exp-fp".to_owned(),
        tokens: Default::default(),
        redaction: Default::default(),
    }
}

#[test]
fn skill_learning_loop_stages_validates_approves_applies_and_rolls_back() -> TestResult {
    let (temp, h) = harness()?;
    std::fs::write(temp.path().join("src.rs"), "pub fn retry() {}\n")?;
    std::fs::write(
        temp.path().join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"1.2.0\"\nedition = \"2024\"\n[lib]\npath = \"src.rs\"\n",
    )?;
    std::fs::write(
        temp.path().join("Cargo.lock"),
        "version = 4\n\n[[package]]\nname = \"demo\"\nversion = \"1.2.0\"\n",
    )?;
    std::fs::write(
        temp.path().join(".harness/requirements.toml"),
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nimplementation = [\"src.rs\"]\ngates = [\"check\", \"test\", \"security\", \"arch\"]\nrequired_level = \"unit\"\n",
    )?;
    let gates = ["check", "test", "security", "arch"]
        .iter()
        .map(|gate| format!("[[gates]]\nid = \"{gate}\"\ncommand = [\"true\"]\nlevel = \"unit\"\n"))
        .collect::<String>();
    std::fs::write(temp.path().join(".harness/quality-gates.toml"), gates)?;
    let requirements = h.requirements()?;
    let requirement = requirements.by_id("A").ok_or("requirement A missing")?;
    let fingerprint = axvora_harness::evidence::fingerprint(&h, requirement, &h.gates()?)?;
    for (id, gate) in [
        ("EV-1", "check"),
        ("EV-2", "test"),
        ("EV-3", "security"),
        ("EV-4", "arch"),
    ] {
        evidence(&h, id, gate, "T-A", &fingerprint.digest)?;
    }
    let outcome = learning::record(
        &h,
        ExperienceInput {
            kind: ExperienceKind::IntegrationPattern,
            source_task: Some("T-A".to_owned()),
            summary: "Integrated AXVORA HTTP client with bounded retries".to_owned(),
            business_requirement: Some("A".to_owned()),
            axvora_version: Some("1.2.0".to_owned()),
            repository_revision: Some("abc123".to_owned()),
            evidence_ids: vec![
                "EV-1".to_owned(),
                "EV-2".to_owned(),
                "EV-3".to_owned(),
                "EV-4".to_owned(),
            ],
            validation: ValidationSummary {
                compilation: Some(true),
                tests: Some(true),
                security: Some(true),
                architecture: Some(true),
                gate_ids: vec![
                    "check".to_owned(),
                    "test".to_owned(),
                    "security".to_owned(),
                    "arch".to_owned(),
                ],
                ..ValidationSummary::default()
            },
            ..ExperienceInput::default()
        },
    )?;
    let experience_id = outcome.id().to_owned();
    let report = extract_from_envelope(
        &h,
        &experience_id,
        ExtractionEnvelope {
            artifacts: vec![CandidateArtifact {
                kind: "skill".to_owned(),
                title: "Retry idempotent AXVORA calls".to_owned(),
                summary: "bounded retry".to_owned(),
                content: "Retry only idempotent calls.".to_owned(),
                axvora_versions: vec!["1.2".to_owned()],
                required_gates: vec!["test".to_owned()],
                skill: Some(SkillProposal {
                    target: "axvora-retry".to_owned(),
                    action: SkillAction::Create,
                    section: None,
                    content: SKILL_MD.to_owned(),
                }),
                recipe: None,
            }],
        },
    )?;
    let artifact_id = report.created.first().ok_or("no artifact created")?.clone();

    let validation = learning::validate(&h, &artifact_id)?;
    assert!(validation.passed, "{:?}", validation.failures);
    assert_eq!(validation.state, LifecycleState::Validated);
    let approved = learning::approve(&h, &artifact_id, "alice", "verified against real gates")?;
    assert_eq!(approved.state, LifecycleState::Approved);

    let message = learning::skills::apply(&h, &artifact_id)?;
    assert!(message.contains("axvora-retry"));
    let path = h.root().join(".agents/skills/axvora-retry/SKILL.md");
    let text = std::fs::read_to_string(&path)?;
    assert!(text.contains("axvora-learning:"));
    assert!(text.contains("Retry only idempotent calls."));
    let active = retrieval::activate(&h, &artifact_id)?;
    assert_eq!(active.state, LifecycleState::Active);
    assert_eq!(
        path.ancestors()
            .filter(|p| p.ends_with(".agents/skills"))
            .count(),
        1
    );

    let rolled = learning::rollback(&h, &artifact_id, 3)?;
    assert_eq!(rolled.state, LifecycleState::Validated);
    assert!(rolled.approval.is_none());
    assert!(rolled.revision > active.revision);
    Ok(())
}

#[test]
fn curator_merges_duplicates_quarantines_contradictions_and_expires_versions() -> TestResult {
    let (_temp, h) = harness()?;
    evidence(&h, "EV-1", "test", "T-A", "curator-fixture")?;
    learning::store::insert_experience(&h, seeded_experience(Scope::project("AXVORA")))?;
    let mut artifacts = axvora_harness::learning::store::read_artifacts(&h)?;
    let mut duplicate_a = skill_artifact("KB-1", Scope::project("AXVORA"), LifecycleState::Active);
    duplicate_a.title = "HTTP retry policy".to_owned();
    duplicate_a.content = "Retry idempotent requests with backoff.".to_owned();
    let mut duplicate_b = duplicate_a.clone();
    duplicate_b.id = "KB-2".to_owned();
    duplicate_b.updated_at = "2025-01-01T00:00:00Z".to_owned();
    let mut contradiction_a =
        skill_artifact("KB-3", Scope::project("AXVORA"), LifecycleState::Active);
    contradiction_a.kind = ArtifactKind::Fact;
    contradiction_a.skill = None;
    contradiction_a.title = "HTTP retry policy window".to_owned();
    contradiction_a.content = "Always retry after one second.".to_owned();
    let mut contradiction_b = contradiction_a.clone();
    contradiction_b.id = "KB-4".to_owned();
    contradiction_b.title = "HTTP retry policy timeout".to_owned();
    contradiction_b.content = "Never retry after a timeout.".to_owned();
    let mut stale = skill_artifact("KB-5", Scope::project("AXVORA"), LifecycleState::Active);
    stale.applicability.axvora_versions = vec!["1.0".to_owned()];
    stale.provenance.axvora_version = "1.0.0".to_owned();
    artifacts.artifacts = vec![
        duplicate_a,
        duplicate_b,
        contradiction_a,
        contradiction_b,
        stale,
    ];
    axvora_harness::learning::store::write_artifacts(&h, &mut artifacts)?;

    let requirements_before = std::fs::read_to_string(h.root().join(".harness/requirements.toml"))?;
    let gates_before = std::fs::read_to_string(h.root().join(".harness/quality-gates.toml"))?;
    let report = learning::curate(
        &h,
        learning::curator::CuratorOptions {
            dry_run: false,
            current_version: Some("2.0.0".to_owned()),
            now: Some("2026-06-01T00:00:00Z".to_owned()),
        },
    )?;
    assert!(report.duplicates_merged >= 1, "{report:?}");
    assert!(report.contradictions_quarantined >= 2, "{report:?}");
    assert!(report.stale >= 1, "{report:?}");
    let after = axvora_harness::learning::store::read_artifacts(&h)?;
    assert!(
        after
            .artifacts
            .iter()
            .any(|artifact| artifact.state == LifecycleState::Superseded)
    );
    assert!(
        after
            .artifacts
            .iter()
            .filter(|artifact| artifact.state == LifecycleState::Quarantined)
            .count()
            >= 2
    );
    assert!(
        after
            .artifacts
            .iter()
            .any(|artifact| artifact.id == "KB-5" && artifact.state == LifecycleState::Stale)
    );
    assert_eq!(
        requirements_before,
        std::fs::read_to_string(h.root().join(".harness/requirements.toml"))?
    );
    assert_eq!(
        gates_before,
        std::fs::read_to_string(h.root().join(".harness/quality-gates.toml"))?
    );
    Ok(())
}

#[test]
fn verified_task_is_observed_with_evidence_and_gate_classes() -> TestResult {
    let temp = tempfile::tempdir()?;
    store::init(temp.path())?;
    std::fs::write(
        temp.path().join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"1.2.0\"\nedition = \"2024\"\n[lib]\npath = \"src.rs\"\n",
    )?;
    std::fs::write(
        temp.path().join("src.rs"),
        "pub fn answer() -> u32 { 42 }\n",
    )?;
    std::fs::write(
        temp.path().join("Cargo.lock"),
        "version = 4\n\n[[package]]\nname = \"demo\"\nversion = \"1.2.0\"\n",
    )?;
    std::fs::write(
        temp.path().join(".harness/requirements.toml"),
        "[[requirements]]\nid = \"A\"\ntitle = \"A\"\nacceptance = [\"works\"]\nimplementation = [\"src.rs\"]\ngates = [\"check\", \"test\", \"security\", \"arch\"]\nrequired_level = \"unit\"\n",
    )?;
    let gates = ["check", "test", "security", "arch"]
        .iter()
        .map(|gate| {
            format!(
                "[[gates]]\nid = \"{gate}\"\ncommand = [\"sh\", \"-c\", \"exit 0\"]\nlevel = \"unit\"\n"
            )
        })
        .collect::<String>();
    std::fs::write(temp.path().join(".harness/quality-gates.toml"), gates)?;
    let h = Harness::open(temp.path())?;
    tasks::sync(&h)?;
    tasks::start(&h, Some("T-A"))?;
    tasks::complete(&h, Some("T-A"))?;
    tasks::review_outcome(&h, Some("T-A"), true, "reviewer", &[])?;
    let report = tasks::verify(&h, Some("T-A"), &[], false)?;
    assert_eq!(report.status, axvora_harness::model::TaskStatus::Verified);
    let experiences = axvora_harness::learning::store::read_experiences(&h)?;
    let observed = experiences
        .experiences
        .first()
        .ok_or("no experience recorded")?;
    assert_eq!(observed.kind, ExperienceKind::TaskCompleted);
    assert_eq!(observed.source_task, "T-A");
    assert!(!observed.evidence_ids.is_empty());
    assert_eq!(observed.validation.compilation, Some(true));
    assert_eq!(observed.validation.tests, Some(true));
    assert_eq!(observed.validation.security, Some(true));
    assert_eq!(observed.validation.architecture, Some(true));
    assert!(observed.session.is_some());
    Ok(())
}
