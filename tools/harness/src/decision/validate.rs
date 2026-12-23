//! Cross-type validation of model answers against the requested questions.

use std::collections::{BTreeMap, BTreeSet};

use super::DecisionError;
use super::wire::{SystemOneAnswer, SystemOneQuestion};

const PROBABILITY_SUM_TOLERANCE: f64 = 0.01;
const SCORE_VALUE_TOLERANCE: f64 = 0.01;

pub(super) fn validate_answer(
    question: &SystemOneQuestion,
    answer: &SystemOneAnswer,
) -> Result<(), DecisionError> {
    match (question, answer) {
        (
            SystemOneQuestion::Choice { criteria, .. },
            SystemOneAnswer::Choice {
                choice,
                probabilities,
                confidence,
            },
        ) => {
            let expected: BTreeSet<_> = criteria.keys().collect();
            let actual: BTreeSet<_> = probabilities.keys().collect();
            let highest_probability = probabilities.values().copied().fold(0.0_f64, f64::max);
            let expected_choice = probabilities
                .iter()
                .find(|(_, probability)| **probability == highest_probability)
                .map(|(key, _)| key);
            if !expected.contains(&choice)
                || expected != actual
                || !valid_probability_map(probabilities.values().copied())
                || !valid_unit_interval(*confidence)
                || expected_choice != Some(choice)
            {
                return Err(DecisionError::InvalidResponse);
            }
        }
        (SystemOneQuestion::Noul { .. }, SystemOneAnswer::Noul { noul }) => {
            if !valid_unit_interval(*noul) {
                return Err(DecisionError::InvalidResponse);
            }
        }
        (
            SystemOneQuestion::Score { criteria, .. },
            SystemOneAnswer::Score {
                score,
                legend,
                probabilities,
                confidence,
            },
        ) => {
            let expected_legend: BTreeMap<_, _> = criteria
                .iter()
                .enumerate()
                .map(|(index, criterion)| (index.to_string(), criterion.clone()))
                .collect();
            let expected_probabilities: BTreeSet<_> = expected_legend.keys().collect();
            let actual_probabilities: BTreeSet<_> = probabilities.keys().collect();
            if !score.is_finite()
                || !(0.0..=(criteria.len() - 1) as f64).contains(score)
                || *legend != expected_legend
                || expected_probabilities != actual_probabilities
                || !valid_probability_map(probabilities.values().copied())
                || !valid_unit_interval(*confidence)
                || !score_close_enough(
                    *score,
                    probabilities
                        .iter()
                        .map(|(index, probability)| {
                            index
                                .parse::<usize>()
                                .map_or(f64::NAN, |index| index as f64 * probability)
                        })
                        .sum(),
                )
            {
                return Err(DecisionError::InvalidResponse);
            }
        }
        _ => return Err(DecisionError::InvalidResponse),
    }
    Ok(())
}

fn valid_unit_interval(value: f64) -> bool {
    value.is_finite() && (0.0..=1.0).contains(&value)
}

fn valid_probability_map(values: impl Iterator<Item = f64>) -> bool {
    let mut count = 0;
    let mut sum = 0.0;
    for value in values {
        if !valid_unit_interval(value) {
            return false;
        }
        count += 1;
        sum += value;
    }
    count >= 2 && sum.is_finite() && (sum - 1.0).abs() <= PROBABILITY_SUM_TOLERANCE
}

fn score_close_enough(actual: f64, expected: f64) -> bool {
    expected.is_finite() && (actual - expected).abs() <= SCORE_VALUE_TOLERANCE
}
