//! CLI for the continuous-learning subsystem. One `learn` command group
//! keeps the top-level surface small.

use super::{Harness, HarnessError, Result, print_json};
use crate::learning::artifact::ArtifactKind;
use crate::learning::curator::CuratorOptions;
use crate::learning::model::{LifecycleState, Scope};

use crate::learning::reflect;
use crate::learning::retrieval::{self, RecallQuery};
use crate::learning::{self, ExperienceInput};
use render::{parse_api, parse_failed, parse_measurement, read_run, show};

mod args;
mod knowledge;
mod migrate;
mod packs;
mod render;

pub use args::LearnCommand;

pub(super) fn learn_command(h: &Harness, command: LearnCommand, json: bool) -> Result<()> {
    match command {
        LearnCommand::Record {
            task,
            kind,
            summary,
            requirement,
            capabilities,
            decisions,
            api,
            patterns,
            failed,
            errors,
            fixes,
            architecture,
            corrections,
            measurements,
            evidence,
            axvora_version,
            input_tokens,
            output_tokens,
            ecosystem,
        } => {
            let input = ExperienceInput {
                kind: kind.into(),
                source_task: task,
                scope: ecosystem.then_some(Scope::Ecosystem),
                summary,
                business_requirement: requirement,
                selected_capabilities: capabilities,
                decisions,
                api_usage: api.iter().map(|entry| parse_api(entry)).collect(),
                successful_patterns: patterns,
                failed_approaches: failed.iter().map(|entry| parse_failed(entry)).collect(),
                error_classifications: errors,
                verified_fixes: fixes,
                architecture_decisions: architecture,
                manual_corrections: corrections,
                performance_measurements: measurements
                    .iter()
                    .map(|entry| parse_measurement(entry))
                    .collect(),
                evidence_ids: evidence,
                axvora_version,
                tokens: crate::learning::record::TokenUsage {
                    input_tokens,
                    output_tokens,
                },
                ..ExperienceInput::default()
            };
            let outcome = learning::record(h, input)?;
            if outcome.is_created()
                && let Err(error) = learning::auto_learn(h, outcome.id())
            {
                eprintln!("warning: automatic extraction was not completed: {error}");
            }
            if json {
                print_json(&serde_json::json!({
                    "id": outcome.id(),
                    "created": outcome.is_created(),
                }))
            } else {
                println!(
                    "{} {}",
                    if outcome.is_created() {
                        "recorded"
                    } else {
                        "duplicate"
                    },
                    outcome.id()
                );
                Ok(())
            }
        }
        LearnCommand::Reflect { experience, max } => {
            let experiences = learning::experience::list(h)?;
            let experience = experiences
                .iter()
                .find(|item| item.id == experience)
                .ok_or_else(|| HarnessError::Usage(format!("unknown experience {experience}")))?;
            let contract = reflect::contract(
                experience,
                max.unwrap_or(h.config_file.learning.reflection_max_candidates),
            );
            print_json(&contract)
        }
        LearnCommand::Extract { experience, from } => {
            let report = match from {
                Some(path) => reflect::extract_from_file(h, &experience, &path)?,
                None => crate::learning::extract::extract_deterministic(h, &experience)?,
            };
            for id in &report.created {
                println!("staged {id}");
            }
            for id in &report.duplicates {
                println!("duplicate {id}");
            }
            Ok(())
        }
        LearnCommand::List {
            state,
            kind,
            experiences,
            session,
        } => {
            if experiences {
                let experiences: Vec<_> = learning::experience::list(h)?
                    .into_iter()
                    .filter(|experience| {
                        session
                            .as_ref()
                            .is_none_or(|session| experience.session.as_ref() == Some(session))
                    })
                    .collect();
                if json {
                    return print_json(&experiences);
                }
                for experience in experiences {
                    println!(
                        "{} [{}] {}",
                        experience.id,
                        experience.kind.as_str(),
                        experience.summary
                    );
                }
                return Ok(());
            }
            let state = state
                .as_deref()
                .map(|state| {
                    LifecycleState::parse(state)
                        .ok_or_else(|| HarnessError::Usage(format!("unknown state {state}")))
                })
                .transpose()?;
            let kind = kind
                .as_deref()
                .map(|kind| {
                    ArtifactKind::parse(kind)
                        .ok_or_else(|| HarnessError::Usage(format!("unknown kind {kind}")))
                })
                .transpose()?;
            let artifacts = learning::list(h, state, kind)?;
            if json {
                print_json(&artifacts)
            } else if artifacts.is_empty() {
                println!("no matching knowledge");
                Ok(())
            } else {
                for artifact in artifacts {
                    println!(
                        "{} [{} {}] {}",
                        artifact.id,
                        artifact.kind.as_str(),
                        artifact.state.as_str(),
                        artifact.title
                    );
                }
                Ok(())
            }
        }
        LearnCommand::Show { id, full } => show(h, &id, full, json),
        LearnCommand::Validate { id } => {
            let outcome = learning::validate(h, &id)?;
            if json {
                print_json(&serde_json::json!({
                    "artifact": outcome.artifact,
                    "state": outcome.state.as_str(),
                    "passed": outcome.passed,
                    "gates_checked": outcome.gates_checked,
                    "failures": outcome.failures,
                }))
            } else {
                println!(
                    "{} {} ({})",
                    outcome.artifact,
                    outcome.state.as_str(),
                    if outcome.passed { "passed" } else { "failed" }
                );
                for failure in &outcome.failures {
                    println!("  - {failure}");
                }
                Ok(())
            }
        }
        LearnCommand::Approve {
            id,
            actor,
            rationale,
        } => {
            let artifact = learning::approve(h, &id, &actor, &rationale)?;
            println!("{} {}", artifact.id, artifact.state.as_str());
            Ok(())
        }
        LearnCommand::Reject { id, reason } => {
            let artifact = learning::reject(h, &id, &reason)?;
            println!("{} {}", artifact.id, artifact.state.as_str());
            Ok(())
        }
        LearnCommand::Apply { id } => {
            let artifact = retrieval::activate(h, &id)?;
            let message = match artifact.kind {
                ArtifactKind::Skill => learning::skills::apply(h, &id)?,
                ArtifactKind::Recipe => learning::recipe_catalog::apply_catalog(h, &id)?,
                _ => {
                    return Err(HarnessError::Usage(format!(
                        "{id} is {}; apply handles skill and recipe artifacts, use feedback for others",
                        artifact.kind.as_str()
                    )));
                }
            };
            println!("{message}");
            Ok(())
        }
        LearnCommand::Recall {
            task,
            query,
            tags,
            capabilities,
            version,
            max,
            full,
            no_record,
        } => {
            let mut tags = tags;
            let mut capabilities = capabilities;
            let mut requirement_text = None;
            if let Some(task_id) = &task {
                let snapshot = h.snapshot_full()?;
                let requirements = h.requirements()?;
                if let Some(task) = snapshot.tasks.by_id(task_id)
                    && let Some(requirement) = requirements.by_id(&task.requirement)
                {
                    tags.extend(requirement.tags.clone());
                    capabilities.extend(requirement.tags.clone());
                    requirement_text =
                        Some(format!("{} {}", requirement.title, requirement.description));
                }
            }
            let report = retrieval::recall(
                h,
                &RecallQuery {
                    tags,
                    capability_ids: capabilities,
                    text: query.unwrap_or_default(),
                    requirement: requirement_text,
                    axvora_version: version,
                    max_results: max,
                    ..RecallQuery::default()
                },
            )?;
            if !no_record {
                retrieval::record_retrieval(h, &report)?;
            }
            if json {
                print_json(&report)
            } else if report.results.is_empty() {
                println!("no relevant learned knowledge");
                Ok(())
            } else {
                for result in &report.results {
                    println!(
                        "{} [{}] {:.1} ~{} tok: {}",
                        result.id,
                        result.kind.as_str(),
                        result.score,
                        result.token_estimate,
                        result.title
                    );
                    println!("  {}", result.summary);
                    if full {
                        let artifact = retrieval::activate(h, &result.id)?;
                        println!("{}", artifact.content);
                    }
                }
                Ok(())
            }
        }
        LearnCommand::Curator { dry_run, version } => {
            let report = learning::curate(
                h,
                CuratorOptions {
                    dry_run,
                    current_version: version,
                    now: None,
                },
            )?;
            if json {
                print_json(&report)
            } else {
                println!("curator: {}", report.summary());
                for note in &report.notes {
                    println!("  - {note}");
                }
                Ok(())
            }
        }
        LearnCommand::Metrics => {
            let report = learning::metrics(h)?;
            if json {
                print_json(&report)
            } else {
                println!(
                    "overhead {} tok, retrieved {} tok, saved {} tok, {} applications, success rate {}",
                    report.learning_overhead_tokens,
                    report.retrieved_tokens,
                    report.saved_tokens,
                    report.applications,
                    report
                        .success_rate
                        .map(|rate| format!("{rate:.2}"))
                        .unwrap_or_else(|| "unmeasured".to_owned())
                );
                println!("  {}", report.recommendation);
                Ok(())
            }
        }
        LearnCommand::Rollback { id, revision } => {
            let artifact = learning::rollback(h, &id, revision)?;
            println!(
                "{} restored to revision {} (now revision {}, VALIDATED pending re-approval)",
                artifact.id, revision, artifact.revision
            );
            Ok(())
        }
        LearnCommand::Feedback {
            id,
            success,
            failure,
            tokens_saved,
        } => {
            if success == failure {
                return Err(HarnessError::Usage(
                    "pass exactly one of --success or --failure".to_owned(),
                ));
            }
            let message = retrieval::feedback(h, &id, success, tokens_saved)?;
            println!("{message}");
            Ok(())
        }
        LearnCommand::Pack { command } => packs::pack_command(h, command, json),
        LearnCommand::Migrate { command } => migrate::migrate_command(h, command, json),
        LearnCommand::Pin { id, off } => knowledge::pin_command(h, &id, off, json),
        LearnCommand::Graph { format } => knowledge::graph_command(h, format, json),
        LearnCommand::Evaluate {
            baseline,
            treatment,
        } => {
            let baseline = read_run(&baseline)?;
            let treatment = read_run(&treatment)?;
            let report = learning::evaluation::analyze(&baseline, &treatment);
            if json {
                print_json(&report)
            } else {
                println!("verdict: {:?}", report.verdict);
                println!("  {}", report.attribution);
                for (name, metric) in &report.metrics {
                    println!(
                        "  {name}: {:.3} -> {:.3} ({:+.3}){}",
                        metric.baseline,
                        metric.treatment,
                        metric.delta,
                        if metric.improved { " improved" } else { "" }
                    );
                }
                for note in &report.notes {
                    println!("  note: {note}");
                }
                Ok(())
            }
        }
    }
}
