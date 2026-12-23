//! Live System One provider conformance, gated behind explicit authorization.
//!
//! Capabilities are discovered from `/api/show` before any decision is sent;
//! model names alone never imply support. Run only with authorization:
//!
//! ```sh
//! AXVORA_DECISION_MODELS="d3.1-nano:latest,laya:421m-typed-decisions-mlx-fp16" \
//!   cargo test -p axvora-harness --features ollama \
//!   --test systemone_conformance -- --ignored --nocapture
//! ```
#![allow(clippy::expect_used, clippy::unwrap_used)]
#![cfg(any(feature = "ollama", feature = "unsloth"))]

use std::collections::BTreeMap;

use axvora_harness::decision::{
    NoulCriteria, OllamaDecisionClient, OllamaDecisionConfig, SystemOneQuestion, SystemOneRequest,
};
use axvora_harness::inference::{InferenceClient, InferenceConfig, ShowRequest};
use serde_json::json;

fn binary_question() -> SystemOneQuestion {
    SystemOneQuestion::Noul {
        instructions: "Does this text contain a private key?".to_owned(),
        criteria: Some(NoulCriteria {
            false_: Some("No private key".to_owned()),
            true_: Some("Contains a private key".to_owned()),
        }),
    }
}

fn choice_question() -> SystemOneQuestion {
    SystemOneQuestion::Choice {
        instructions: "Which route fits a one-line typo fix?".to_owned(),
        criteria: BTreeMap::from([
            ("deterministic".to_owned(), Some("Rules only".to_owned())),
            ("review".to_owned(), Some("Requires review".to_owned())),
        ]),
    }
}

fn score_question() -> SystemOneQuestion {
    SystemOneQuestion::Score {
        instructions: "Rate the clarity of a short docstring.".to_owned(),
        criteria: vec![
            "poor".to_owned(),
            "acceptable".to_owned(),
            "good".to_owned(),
        ],
    }
}

fn request_with(model: &str, questions: BTreeMap<String, SystemOneQuestion>) -> SystemOneRequest {
    SystemOneRequest {
        model: model.to_owned(),
        state: json!({"task": "provider conformance"}),
        questions,
        keep_alive: None,
    }
}

#[test]
#[ignore = "requires local Ollama with decision-capable models and explicit authorization"]
fn ollama_live_decision_conformance() {
    let inference = InferenceClient::new(InferenceConfig::default()).expect("local client");
    let decision =
        OllamaDecisionClient::new(OllamaDecisionConfig::default()).expect("local client");
    let models = std::env::var("AXVORA_DECISION_MODELS")
        .unwrap_or_else(|_| "d3.1-nano:latest,laya:421m-typed-decisions-mlx-fp16".to_owned());

    let mut exercised = 0;
    for model in models
        .split(',')
        .map(str::trim)
        .filter(|model| !model.is_empty())
    {
        let show = match inference.show(&ShowRequest {
            model: model.to_owned(),
            verbose: Some(false),
        }) {
            Ok(show) => show,
            Err(_) => {
                eprintln!("skip {model}: not installed");
                continue;
            }
        };
        if !show
            .capabilities
            .iter()
            .any(|capability| capability == "decision")
        {
            eprintln!(
                "skip {model}: capabilities {:?} lack decision",
                show.capabilities
            );
            continue;
        }
        exercised += 1;

        for (label, question) in [
            ("binary", binary_question()),
            ("choice", choice_question()),
            ("score", score_question()),
        ] {
            let request = request_with(model, BTreeMap::from([("q".to_owned(), question)]));
            let response = decision.decide(&request).expect("single decision");
            eprintln!("{model} {label} usage {:?}", response.usage);
        }

        let batch = request_with(
            model,
            BTreeMap::from([
                ("sensitive".to_owned(), binary_question()),
                ("route".to_owned(), choice_question()),
                ("quality".to_owned(), score_question()),
            ]),
        );
        let response = decision.decide(&batch).expect("batched decision");
        eprintln!("{model} batch usage {:?}", response.usage);
    }
    assert!(
        exercised > 0,
        "no installed decision-capable model was exercised"
    );
}
