//! Storage path safety and bounds.

use std::path::Path;

use axvora_harness::learning::store::LearningPaths;

#[test]
fn history_paths_cannot_escape_the_learning_root() {
    let paths = LearningPaths::new(Path::new("/tmp/axvora-project"));
    let directory = paths.history_dir("../../outside");
    assert!(directory.starts_with(paths.dir()));
    assert!(!directory.to_string_lossy().contains(".."));
}
