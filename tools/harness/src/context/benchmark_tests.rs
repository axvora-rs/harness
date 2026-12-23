use super::*;
use crate::context::{build_doc_index, build_semantic_index};

fn write(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)?;
    Ok(())
}

#[test]
fn benchmark_measures_the_actual_corpus() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let filler = "fn unrelated_helper() {}\n".repeat(40);
    write(
        &root.join("tools/fixture-crate/Cargo.toml"),
        "[package]\nname = \"fixture-crate\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("tools/fixture-crate/src/lib.rs"),
        &format!("pub struct AlphaWidget;\n{filler}pub struct BetaWidget;\n"),
    )?;
    write(
        &root.join("docs/guide.md"),
        "# AlphaWidget guide\n\nHow AlphaWidget integrates with the harness.\n",
    )?;
    build_semantic_index(root)?;
    build_doc_index(root)?;

    let report = run_benchmarks(root)?;

    assert!(report.corpus_file_count >= 2);
    assert!(report.corpus_bytes > 0);
    assert!(report.corpus_tokens > 0);
    assert!(!report.scenarios.is_empty(), "expected measured scenarios");
    for scenario in &report.scenarios {
        assert!(scenario.baseline_tokens > 0);
        let expected = reduction_pct(scenario.baseline_tokens, scenario.full_pipeline_tokens);
        assert!((scenario.token_reduction_pct - expected).abs() < f64::EPSILON);
        let expected_tool = reduction_pct(scenario.raw_tool_bytes, scenario.compressed_tool_bytes);
        assert!((scenario.tool_bytes_reduction_pct - expected_tool).abs() < f64::EPSILON);
        assert!(scenario.raw_tool_bytes > 0);
    }
    // Hit-less or empty runs must never claim the target.
    if report.scenarios.iter().any(|s| s.retrieval_hits == 0) {
        assert!(!report.target_met);
    }
    Ok(())
}

#[test]
fn benchmark_on_empty_corpus_reports_no_scenarios() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let report = run_benchmarks(tmp.path())?;
    assert_eq!(report.corpus_file_count, 0);
    assert!(report.scenarios.is_empty());
    assert_eq!(report.average_token_reduction_pct, 0.0);
    assert_eq!(report.average_tool_reduction_pct, 0.0);
    assert!(!report.target_met);
    Ok(())
}
