use super::*;

#[test]
fn session_review_separates_facts_from_assertions() {
    let (_directory, h) = project();
    let id = active_goal(&h, None);
    let review = goal::review(&h, &id).expect("review");
    assert_eq!(review.goal, id);
    assert!(review.verified_requirements.is_empty());
    assert_eq!(review.remaining_requirements, vec!["REQ-A".to_owned()]);
    assert!(
        review
            .assertions
            .iter()
            .all(|line| !line.contains("completion claimed")),
        "no completion was claimed: {:?}",
        review.assertions
    );
    assert!(
        review.unresolved.iter().any(|line| line.contains("unit")),
        "missing gate evidence is unresolved: {:?}",
        review.unresolved
    );
    assert!(
        review
            .recommended
            .iter()
            .any(|line| line.contains("T-REQ-A")),
        "a ready task is recommended: {:?}",
        review.recommended
    );
}

#[test]
fn unknown_usage_is_never_treated_as_zero() {
    let (_directory, h) = project();
    let id = active_goal(&h, Some(100));
    let reservation = goal::reserve_budget(&h, &id, 30, 1).expect("reserve");
    let entry = goal::settle(
        &h,
        &id,
        goal::Charge {
            reservation,
            basis: UsageBasis::Unknown,
            input_tokens: 0,
            cached_input_tokens: 0,
            output_tokens: 0,
            model_calls: 1,
            attempts: 1,
            duration_ms: 5,
            note: Some("runtime reported no usage".to_owned()),
        },
    )
    .expect("settle");
    assert_eq!(entry.charged_tokens, 30);
    let goal = goal::show(&h, &id).expect("show");
    assert_eq!(goal.usage.consumed_tokens, 30);
    assert_eq!(goal.usage.unknown_calls, 1);
}

#[test]
fn goal_prompt_routes_skills_through_the_adaptive_pipeline() {
    use axvora_harness::goal::{AcceptanceSpec, CreateRequest};

    let (directory, h) = project();
    let skill_dir = directory.path().join(".agents/skills/tenancy");
    fs::create_dir_all(&skill_dir).expect("skill dir");
    fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: tenancy\ndescription: Tenant isolation boundaries\ncapabilities: tenancy\n---\n# Tenancy\n",
    )
    .expect("skill");
    fs::write(
        directory.path().join(".harness/skill-lock.json"),
        r#"{"schema":1,"skills":[{"name":"tenancy","source":"project:.agents/skills/tenancy","scope":"project","compatibility":[],"activation":["tenancy"],"review":"local-repository","limitations":[]}],"routes":[{"tag":"tenancy","skills":["tenancy"]}]}"#,
    )
    .expect("lock");

    let id = goal::create(
        &h,
        CreateRequest {
            title: "Routing goal".to_owned(),
            objective: "Verify tenancy isolation".to_owned(),
            requirements: vec!["REQ-A".to_owned()],
            acceptance: vec![AcceptanceSpec {
                statement: "routing selects the reviewed skill".to_owned(),
                requirement: Some("REQ-A".to_owned()),
                gate: None,
            }],
            repositories: Vec::new(),
            paths: Vec::new(),
            token_limit: None,
            model_call_limit: None,
            attempt_limit: None,
            duration_limit_secs: None,
        },
    )
    .expect("goal")
    .id;
    goal::activate(&h, &id, "user", Some("approved")).expect("activate");

    let prompt = goal::compose(&h, &id).expect("prompt");
    assert!(
        prompt.skills.iter().any(|skill| skill.name == "tenancy"),
        "routing must select the reviewed skill for the goal: {:?}",
        prompt.skills
    );
    let recorded = goal::show(&h, &id).expect("show");
    let routing = recorded.prompts[0]
        .routing
        .as_ref()
        .expect("routing evidence persisted");
    assert_eq!(routing.schema, 1);
    assert!(routing.selected.iter().any(|id| id == "skill:tenancy"));
    assert!(!routing.policy_revision.is_empty());
    assert!(routing.budget_tokens > 0);
}

#[test]
fn routing_evidence_is_bounded_and_backward_compatible() {
    use axvora_harness::model::GoalPromptRecord;

    // A record written before routing existed has no `routing` field.
    let legacy = r#"{"id":"P-1","session":"S-1","goal_revision":1,"fingerprint":"f","valid":true,"text_sha256":"h","text_chars":3,"generated_at":"t"}"#;
    let record: GoalPromptRecord = serde_json::from_str(legacy).expect("legacy record");
    assert!(record.routing.is_none());
    assert!(record.skills.is_empty());

    // New records round-trip with the versioned evidence.
    let with_routing = r#"{"id":"P-2","session":"S-1","goal_revision":1,"fingerprint":"f","skills":["tenancy"],"routing":{"schema":1,"stage":"bundle","catalog_revision":"c","policy_revision":"p","short_circuited":false,"selected":["skill:tenancy"],"rejected":[],"reasons":["capability_match: provides tenancy"],"budget_tokens":4000,"estimated_tokens":120},"valid":true,"text_sha256":"h","text_chars":3,"generated_at":"t"}"#;
    let record: GoalPromptRecord = serde_json::from_str(with_routing).expect("routed record");
    let routing = record.routing.as_ref().expect("routing");
    assert_eq!(routing.schema, 1);
    assert_eq!(routing.selected, ["skill:tenancy"]);
    assert_eq!(routing.budget_tokens, 4_000);
    let round_trip = serde_json::to_string(&record).expect("serialize");
    assert!(round_trip.contains("\"routing\""));
}
