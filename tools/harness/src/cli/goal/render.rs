//! Human-readable goal rendering kept out of command dispatch.

use crate::model::Goal;

/// Print one goal and its live budget, criteria, blockers, waits, and lease.
pub(super) fn show(goal: &Goal) {
    println!("{} {}", goal.id, goal.title);
    println!(
        "  status: {} ({})",
        goal.status.as_str(),
        goal.status_reason.as_deref().unwrap_or("-")
    );
    println!("  objective: {}", goal.objective);
    println!(
        "  revision: {} authorized by {}",
        goal.revision,
        goal.authorized_by.as_deref().unwrap_or("-")
    );
    println!(
        "  budget: {} tokens used, {} reserved, limit {}",
        goal.usage.consumed_tokens,
        goal.usage.outstanding_tokens(),
        goal.budget
            .token_limit
            .map(|limit| limit.to_string())
            .unwrap_or_else(|| "unbounded".to_owned())
    );
    println!(
        "  calls: {} ({} unknown), attempts {}",
        goal.usage.consumed_calls, goal.usage.unknown_calls, goal.usage.attempts
    );
    println!("  criteria: {}", goal.acceptance.len());
    for criterion in &goal.acceptance {
        println!(
            "    {} [{}] {}",
            criterion.id,
            if criterion.satisfied_at.is_some() {
                "met"
            } else {
                "open"
            },
            criterion.statement
        );
    }
    println!("  open blockers: {}", goal.open_blockers().count());
    println!("  open waits: {}", goal.open_waits().count());
    if let Some(lease) = &goal.lease {
        println!(
            "  lease: {} epoch {} until {}",
            lease.session, lease.epoch, lease.expires_at
        );
    }
}

/// Print a structured session review: facts, assertions, hypotheses, and
/// unresolved conditions are visibly distinct.
pub(super) fn review(review: &crate::goal::SessionReview) {
    println!(
        "{} {} (revision {}, {})",
        review.goal, review.title, review.revision, review.status
    );
    println!("  session: {}", review.session);
    for line in &review.facts {
        println!("  fact: {line}");
    }
    for line in &review.assertions {
        println!("  assertion: {line}");
    }
    for line in &review.hypotheses {
        println!("  hypothesis: {line}");
    }
    for line in &review.unresolved {
        println!("  unresolved: {line}");
    }
    for line in &review.recommended {
        println!("  next: {line}");
    }
    println!(
        "  budget: {} used, {} reserved, remaining {}, unknown calls {}",
        review.budget.consumed_tokens,
        review.budget.reserved_tokens,
        review
            .budget
            .remaining_tokens
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unbounded".to_owned()),
        review.budget.unknown_calls
    );
}

/// Print continuation-prompt provenance without printing prompt text.
pub(super) fn prompts(records: &[crate::model::GoalPromptRecord]) {
    if records.is_empty() {
        println!("no continuation prompts recorded");
        return;
    }
    for record in records {
        println!(
            "{} valid={} revision={} task={} skills={} chars={} at={}",
            record.id,
            record.valid,
            record.goal_revision,
            record.task.as_deref().unwrap_or("-"),
            if record.skills.is_empty() {
                "-".to_owned()
            } else {
                record.skills.join(",")
            },
            record.text_chars,
            record.generated_at
        );
        if let Some(routing) = &record.routing {
            println!(
                "  routing schema={} stage={} selected={} rejected={} budget={}/{} policy={}",
                routing.schema,
                routing.stage,
                routing.selected.len(),
                routing.rejected.len(),
                routing.estimated_tokens,
                routing.budget_tokens,
                &routing.policy_revision[..routing.policy_revision.len().min(12)]
            );
        }
    }
}
