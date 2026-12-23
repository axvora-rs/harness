//! Generated ecosystem dependency graph.
//!
//! `ecosystem.json` at the ecosystem root describes package and workspace
//! edges. Only the repository-level edges are read here, and a missing graph
//! is not an error: callers can still notify every repository explicitly.

use std::collections::BTreeSet;
use std::io::ErrorKind;

use serde::Deserialize;

use crate::error::{HarnessError, Result};
use crate::store::parse_json_file;

use super::Ecosystem;

#[derive(Deserialize)]
struct Graph {
    #[serde(default)]
    workspace_edges: Vec<Edge>,
}

#[derive(Deserialize)]
struct Edge {
    from_repository: String,
    to_repository: String,
}

impl Ecosystem {
    /// Repositories that depend on `repo`, sorted and deduplicated.
    pub fn dependents_of(&self, repo: &str) -> Result<Vec<String>> {
        let path = self.root().join("ecosystem.json");
        match parse_json_file::<Graph>(&path) {
            Ok(graph) => {
                let mut repos = BTreeSet::new();
                for edge in graph.workspace_edges {
                    if edge.to_repository == repo {
                        repos.insert(edge.from_repository);
                    }
                }
                Ok(repos.into_iter().collect())
            }
            Err(HarnessError::Io(error)) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }
}
