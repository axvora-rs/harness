//! Gate classification shared by experience capture and deterministic
//! artifact validation.

use super::record::TestResult;

/// One gate outcome used to classify an experience.
#[derive(Clone, Debug)]
pub struct GateOutcomeLite {
    pub gate: String,
    pub passed: bool,
}

/// Classify a gate id into a validation dimension.
pub fn classify_gate(gate: &str) -> GateClass {
    let gate = gate.to_ascii_lowercase();
    if gate.contains("test") || gate.contains("nextest") {
        GateClass::Tests
    } else if gate.contains("security") || gate.contains("audit") || gate.contains("deny") {
        GateClass::Security
    } else if gate.contains("arch")
        || gate.contains("doc")
        || gate.contains("package")
        || gate.contains("source-guard")
    {
        GateClass::Architecture
    } else if gate.contains("fmt")
        || gate.contains("check")
        || gate.contains("clippy")
        || gate.contains("build")
        || gate.contains("compile")
    {
        GateClass::Compilation
    } else {
        GateClass::Other
    }
}

/// Validation dimension inferred from a gate id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum GateClass {
    Compilation,
    Tests,
    Security,
    Architecture,
    Other,
}

/// A short test-result list derived from gate outcomes.
pub fn test_results(gates: &[GateOutcomeLite], evidence_ids: &[String]) -> Vec<TestResult> {
    gates
        .iter()
        .filter(|gate| classify_gate(&gate.gate) == GateClass::Tests)
        .map(|gate| TestResult {
            name: gate.gate.clone(),
            status: if gate.passed { "pass" } else { "fail" }.to_owned(),
            evidence_id: evidence_ids.first().cloned(),
        })
        .collect()
}
