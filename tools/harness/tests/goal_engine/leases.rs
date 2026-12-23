use super::*;

#[test]
fn goals_and_budget_survive_restart() {
    let (directory, h) = project();
    let id = active_goal(&h, Some(1_000));
    let reservation = goal::reserve_budget(&h, &id, 50, 1).expect("reserve");
    goal::settle(
        &h,
        &id,
        goal::Charge {
            reservation,
            basis: UsageBasis::Measured,
            input_tokens: 60,
            cached_input_tokens: 10,
            output_tokens: 20,
            model_calls: 1,
            attempts: 1,
            duration_ms: 12,
            note: None,
        },
    )
    .expect("settle");

    let reopened = store::Harness::open(directory.path()).expect("reopen");
    let goal = goal::show(&reopened, &id).expect("show");
    assert_eq!(goal.status, GoalStatus::Active);
    assert_eq!(goal.usage.consumed_tokens, 70);
    assert_eq!(goal.usage.measured_tokens, 70);
    assert_eq!(goal.usage.consumed_calls, 1);
    assert_eq!(goal.budget.token_limit, Some(1_000));
    assert_eq!(goal.authorized_by.as_deref(), Some("user"));
}

#[test]
fn concurrent_reservations_never_overspend() {
    let (_directory, h) = project();
    let id = active_goal(&h, Some(100));
    // Raise the concurrency cap so the token limit, not the hold count, is
    // the binding constraint under contention.
    crate::support::mutate_state_document(&h, |state| {
        state
            .goals
            .by_id_mut(&id)
            .expect("goal")
            .budget
            .max_concurrent_reservations = 100;
        Ok(())
    })
    .expect("raise cap");
    let root = h.root().to_path_buf();
    let barrier = Barrier::new(8);
    let outcomes: Vec<bool> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|index| {
                let root = root.clone();
                let id = id.clone();
                let barrier = &barrier;
                scope.spawn(move || {
                    let h = store::Harness::open(&root).expect("open");
                    h.ensure_session(Some(&format!("agent-{index}")))
                        .expect("session");
                    barrier.wait();
                    match goal::reserve_budget(&h, &id, 20, 1) {
                        Ok(_) => true,
                        Err(HarnessError::Budget(_)) => false,
                        Err(error) => panic!("unexpected error: {error}"),
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("thread"))
            .collect()
    });
    assert_eq!(outcomes.iter().filter(|ok| **ok).count(), 5);
    let goal = goal::show(&h, &id).expect("show");
    assert_eq!(goal.usage.outstanding_tokens(), 100);
}

#[test]
fn continuation_requires_lease_and_is_fenced_by_pause() {
    let (_directory, h) = project();
    let id = active_goal(&h, None);

    let without_lease = goal::decide_round(&h, &id).expect("decide");
    assert!(matches!(
        without_lease.continuation,
        Continuation::Wait { .. }
    ));

    let lease = goal::acquire_lease(&h, &id).expect("lease");
    let decision = goal::decide_round(&h, &id).expect("decide");
    assert!(matches!(
        decision.continuation,
        Continuation::Continue { .. }
    ));

    goal::pause(&h, &id, "user", Some("stop")).expect("pause");
    let refused = goal::authorize_execution(&h, &id, lease.epoch);
    assert!(refused.is_err(), "a paused goal must fence its old lease");
    let after = goal::decide_round(&h, &id).expect("decide");
    assert!(matches!(
        after.continuation,
        Continuation::Stop {
            reason: StopReason::Paused,
            ..
        }
    ));
}

#[test]
fn stale_epoch_cannot_renew_or_release_a_reacquired_lease() {
    let (_directory, h) = project();
    let id = active_goal(&h, None);
    let old = goal::acquire_lease(&h, &id).expect("first lease");
    let current = goal::acquire_lease(&h, &id).expect("replacement lease");
    assert!(current.epoch > old.epoch);
    assert!(goal::renew_lease(&h, &id, old.epoch).is_err());
    assert!(goal::release_lease(&h, &id, old.epoch).is_err());
    assert!(goal::checkpoint(&h, &id, "stale", old.epoch).is_err());
    let other = store::Harness::open(h.root()).expect("open");
    other.set_agent(Some("other"));
    assert!(goal::checkpoint(&other, &id, "foreign", current.epoch).is_err());
    let checkpoint = goal::checkpoint(&h, &id, "current", current.epoch).expect("checkpoint");
    assert_eq!(checkpoint.summary, "current");
    assert_eq!(goal::show(&h, &id).expect("show").checkpoints.len(), 1);
    goal::authorize_execution(&h, &id, current.epoch).expect("current lease");
    goal::renew_lease(&h, &id, current.epoch).expect("renew");
    goal::release_lease(&h, &id, current.epoch).expect("release");
}

#[test]
fn waiting_on_unchanged_state_makes_no_model_calls() {
    let (_directory, h) = project();
    let id = active_goal(&h, None);
    goal::add_wait(
        &h,
        &id,
        axvora_harness::model::WaitKind::Dependency,
        "T-REQ-A",
        "dependency still running",
        None,
    )
    .expect("wait");
    for _ in 0..5 {
        let report = goal::decide_round(&h, &id).expect("decide");
        assert!(matches!(report.continuation, Continuation::Wait { .. }));
        assert_eq!(report.goal.usage.consumed_calls, 0);
        assert_eq!(report.goal.progress.no_progress_rounds, 0);
    }
}

#[test]
fn duplicate_wake_events_are_idempotent() {
    let (_directory, h) = project();
    let id = active_goal(&h, None);
    let wait = goal::add_wait(
        &h,
        &id,
        axvora_harness::model::WaitKind::Build,
        "build-42",
        "waiting for build",
        None,
    )
    .expect("wait");
    assert!(goal::wake(&h, &id, &wait, "build-42-passed").expect("wake"));
    assert!(!goal::wake(&h, &id, &wait, "build-42-passed").expect("replay"));
    let goal = goal::show(&h, &id).expect("show");
    let condition = goal
        .waits
        .iter()
        .find(|entry| entry.id == wait)
        .expect("wait");
    assert_eq!(condition.satisfied_by.as_deref(), Some("build-42-passed"));
    assert_eq!(goal.status, GoalStatus::Active);
}

#[test]
fn repeated_no_progress_opens_the_circuit_breaker() {
    let (_directory, h) = project();
    let id = active_goal(&h, None);
    goal::acquire_lease(&h, &id).expect("lease");
    let mut last = None;
    for _ in 0..4 {
        last = Some(goal::decide_round(&h, &id).expect("decide"));
    }
    let last = last.expect("decision");
    assert_eq!(last.goal.status, GoalStatus::Stalled);
    assert!(matches!(
        last.continuation,
        Continuation::Stop {
            reason: StopReason::Stalled,
            ..
        }
    ));
}

#[test]
fn stale_completion_claim_reopens_the_goal() {
    let (_directory, h) = project();
    let id = active_goal(&h, None);
    crate::support::mutate_state_document(&h, |state| {
        let goal = state.goals.by_id_mut(&id).expect("goal");
        goal.status = GoalStatus::Completed;
        goal.completion = Some(axvora_harness::model::CompletionClaim {
            claimed_at: "2000-01-01T00:00:00Z".to_owned(),
            claimed_by: "agent".to_owned(),
            fingerprint: "stale".to_owned(),
            criteria: Default::default(),
        });
        Ok(())
    })
    .expect("inject claim");
    let goal = goal::show(&h, &id).expect("show");
    assert_eq!(goal.status, GoalStatus::Verifying);
    assert!(goal.completion.is_none());
}

#[test]
fn external_continuation_authority_is_respected() {
    let (_directory, h) = project_with_config("external");
    let id = active_goal(&h, None);
    goal::acquire_lease(&h, &id).expect("lease");
    let report = goal::decide_round(&h, &id).expect("decide");
    assert!(matches!(
        report.continuation,
        Continuation::Stop {
            reason: StopReason::ExternalAuthority,
            ..
        }
    ));
}

#[test]
fn completion_requires_fresh_evidence_and_verified_tasks() {
    let (_directory, h) = project();
    let id = active_goal(&h, None);
    crate::support::mutate_state_document(&h, |state| {
        let goal = state.goals.by_id_mut(&id).expect("goal");
        goal.status = GoalStatus::Verifying;
        Ok(())
    })
    .expect("force verifying");
    let report = goal::verify(&h, &id).expect("verify");
    assert!(!report.complete);
    assert!(report.unsatisfied().count() > 0);
    assert!(goal::complete(&h, &id, "user").is_err());
    assert_eq!(
        goal::show(&h, &id).expect("show").status,
        GoalStatus::Verifying,
        "a refused completion must not change state"
    );
}
