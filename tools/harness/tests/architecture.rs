// Test code may use expect() for concise fixture setup.
#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Architecture fitness functions.
//!
//! These tests enforce structural invariants that ordinary unit tests miss:
//! cohesive file size, acyclic module dependencies, and dependency direction
//! between the core capabilities and the interface/provider adapters.
//!
//! The scans are deliberately coarse (top-level `use crate::...` statements).
//! They are a backstop for drift, not a proof of layering; explicit review is
//! still required for behaviour that a text scan cannot see.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Target maximum for one source file. Well-factored files stay far below it.
const MAX_LINES: usize = 400;

/// Files already over the budget. This list may only shrink: entries must be
/// split into cohesive modules rather than grow, and a split entry is removed.
const GRANDFATHERED: &[(&str, usize)] = &[
    // SemVer 0.2.0 public + 0.2.1 additive dual shapes (Engineering GO restore).
    ("src/cli/args.rs", 477),
    ("src/cli/context.rs", 430),
    ("src/context/retrieval.rs", 412),
    ("src/model/config.rs", 418),
];

/// Core capability modules: they must not depend on the CLI or on provider
/// process adapters, so every adapter can be added without editing them.
const CORE_MODULES: &[&str] = &[
    "capability",
    "context",
    "evidence",
    "gates",
    "graph",
    "learning",
    "model",
    "recipe",
    "spec",
    "store",
    "tasks",
    "topology",
];

fn source_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn sources() -> Vec<PathBuf> {
    fn walk(directory: &Path, found: &mut Vec<PathBuf>) {
        let entries = fs::read_dir(directory).expect("source directory is readable");
        for entry in entries {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                walk(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                found.push(path);
            }
        }
    }
    let mut found = Vec::new();
    walk(&source_root(), &mut found);
    found.sort();
    found
}

fn relative(path: &Path) -> String {
    path.strip_prefix(source_root().parent().expect("crate root"))
        .expect("source under crate root")
        .to_string_lossy()
        .into_owned()
}

fn line_count(path: &Path) -> usize {
    fs::read_to_string(path)
        .expect("source is utf-8")
        .lines()
        .count()
}

/// Top-level module that owns a source file (`src/cli/learn/mod.rs` -> `cli`).
fn owner_module(path: &Path) -> String {
    path.strip_prefix(source_root())
        .expect("source under src")
        .components()
        .next()
        .expect("at least one component")
        .as_os_str()
        .to_string_lossy()
        .trim_end_matches(".rs")
        .to_owned()
}

fn module_edges() -> BTreeMap<String, BTreeSet<String>> {
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for path in sources() {
        let from = owner_module(&path);
        let text = fs::read_to_string(&path).expect("source is utf-8");
        for line in text.lines() {
            let Some(rest) = line.trim_start().strip_prefix("use crate::") else {
                continue;
            };
            let Some(target) = rest
                .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
                .next()
            else {
                continue;
            };
            if !target.is_empty() && target != from {
                edges
                    .entry(from.clone())
                    .or_default()
                    .insert(target.to_owned());
            }
        }
    }
    edges
}

fn find_cycle(edges: &BTreeMap<String, BTreeSet<String>>) -> Option<Vec<String>> {
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        Visiting,
        Done,
    }
    fn visit(
        node: &str,
        edges: &BTreeMap<String, BTreeSet<String>>,
        marks: &mut BTreeMap<String, Mark>,
        stack: &mut Vec<String>,
    ) -> Option<Vec<String>> {
        match marks.get(node) {
            Some(Mark::Done) => return None,
            Some(Mark::Visiting) => {
                let start = stack.iter().position(|entry| entry == node).unwrap_or(0);
                let mut cycle = stack[start..].to_vec();
                cycle.push(node.to_owned());
                return Some(cycle);
            }
            None => {}
        }
        marks.insert(node.to_owned(), Mark::Visiting);
        stack.push(node.to_owned());
        if let Some(targets) = edges.get(node) {
            for target in targets {
                if let Some(cycle) = visit(target, edges, marks, stack) {
                    return Some(cycle);
                }
            }
        }
        stack.pop();
        marks.insert(node.to_owned(), Mark::Done);
        None
    }
    let mut marks = BTreeMap::new();
    let mut stack = Vec::new();
    for node in edges.keys() {
        if let Some(cycle) = visit(node, edges, &mut marks, &mut stack) {
            return Some(cycle);
        }
    }
    None
}

#[test]
fn source_files_stay_within_the_line_budget() {
    let mut failures = Vec::new();
    for path in sources() {
        let name = relative(&path);
        let lines = line_count(&path);
        match GRANDFATHERED.iter().find(|(entry, _)| *entry == name) {
            Some((_, budget)) if lines > *budget => failures.push(format!(
                "{name}: {lines} lines exceeds its grandfathered {budget}; split it instead of growing it"
            )),
            Some(_) => {}
            None if lines > MAX_LINES => failures.push(format!(
                "{name}: {lines} lines exceeds the {MAX_LINES}-line budget; split by responsibility"
            )),
            None => {}
        }
    }
    assert!(
        failures.is_empty(),
        "file-length budget violated:\n{}",
        failures.join("\n")
    );
}

#[test]
fn grandfathered_entries_are_sorted_and_unique() {
    let names: Vec<&str> = GRANDFATHERED.iter().map(|(name, _)| *name).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted, "GRANDFATHERED must be sorted");
    assert_eq!(
        names.iter().collect::<BTreeSet<_>>().len(),
        names.len(),
        "GRANDFATHERED must not contain duplicates"
    );
}

#[test]
fn crate_modules_have_no_dependency_cycles() {
    let edges = module_edges();
    if let Some(cycle) = find_cycle(&edges) {
        panic!("module dependency cycle: {}", cycle.join(" -> "));
    }
}

#[test]
fn core_capabilities_do_not_depend_on_the_cli() {
    let edges = module_edges();
    let mut failures = Vec::new();
    for (from, targets) in &edges {
        if from != "cli" && targets.contains("cli") {
            failures.push(format!("{from} depends on cli"));
        }
    }
    assert!(
        failures.is_empty(),
        "interface adapters must depend on core, not the reverse:\n{}",
        failures.join("\n")
    );
}

#[test]
fn core_capabilities_do_not_depend_on_provider_process_adapters() {
    let edges = module_edges();
    let mut failures = Vec::new();
    for module in CORE_MODULES {
        let Some(targets) = edges.get(*module) else {
            continue;
        };
        for adapter in ["opencode", "acp", "mcp"] {
            if targets.contains(adapter) {
                failures.push(format!("{module} depends on {adapter}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "provider adapters must stay at the edge:\n{}",
        failures.join("\n")
    );
}

#[test]
fn the_data_model_depends_on_no_state_or_transport() {
    let edges = module_edges();
    let forbidden = [
        "cli", "context", "learning", "opencode", "store", "tasks", "acp", "mcp",
    ];
    let targets = edges.get("model").cloned().unwrap_or_default();
    let violations: Vec<&str> = forbidden
        .iter()
        .copied()
        .filter(|target| targets.contains(*target))
        .collect();
    assert!(
        violations.is_empty(),
        "the model layer must stay a pure data layer; it depends on: {}",
        violations.join(", ")
    );
}

/// Public modules of the crate. Adding one is an API decision: update this
/// contract in the same change that justifies it.
const PUBLIC_MODULES: &[&str] = &[
    "acp",
    "agents",
    "audit",
    "capability",
    "cli",
    "collaboration",
    "context",
    "contracts",
    "decision",
    "doctor",
    "ecosystem",
    "error",
    "evaluate",
    "evidence",
    "gates",
    "goal",
    "graph",
    "handoff",
    "inference",
    "learning",
    "mcp",
    "mcp_harness_goals",
    "mcp_harness_tasks",
    "mcp_harness_tools",
    "mcp_http",
    "mcp_server",
    "model",
    "opencode",
    "plugin_hook",
    "plugin_package",
    "plugin_policy",
    "plugin_stdio",
    "recipe",
    "review",
    "routing",
    "sandbox",
    "spec",
    "store",
    "tasks",
    "topology",
    "worktree",
];

fn crate_root_source() -> String {
    fs::read_to_string(source_root().join("lib.rs")).expect("crate root is readable")
}

#[test]
fn optional_adapters_stay_feature_gated() {
    let text = crate_root_source();
    let lines: Vec<&str> = text.lines().collect();
    for module in ["acp", "decision", "inference", "mcp", "mcp_http"] {
        let declaration = format!("pub mod {module};");
        let position = lines
            .iter()
            .position(|line| line.trim() == declaration)
            .unwrap_or_else(|| panic!("{module} is declared in lib.rs"));
        let previous = lines[..position]
            .iter()
            .rev()
            .find(|line| !line.trim().is_empty())
            .copied()
            .unwrap_or_default();
        assert!(
            previous.trim_start().starts_with("#[cfg("),
            "{module} must stay feature-gated; found `{previous}`"
        );
    }
}

#[test]
fn public_api_surface_is_explicit() {
    let text = crate_root_source();
    let declared: BTreeSet<&str> = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("pub mod "))
        .filter_map(|rest| rest.strip_suffix(';'))
        .collect();
    let expected: BTreeSet<&str> = PUBLIC_MODULES.iter().copied().collect();
    assert_eq!(
        declared, expected,
        "the public module surface changed; update the contract deliberately"
    );
}
