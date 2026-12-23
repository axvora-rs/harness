//! Read-only view of the learning graph: experiences, artifacts,
//! capabilities, supersession, and pins. Hermes exposes a similar graph to
//! make learned knowledge inspectable; this one is deterministic and local.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::store::{read_artifacts, read_experiences};
use crate::error::Result;
use crate::store::Harness;

/// Output format for the graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphFormat {
    Json,
    Mermaid,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GraphNode {
    pub id: String,
    pub kind: String,
    pub label: String,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GraphEdge {
    pub from: String,
    pub to: String,
    pub relation: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct LearningGraph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

/// Build the graph from current learning state.
pub fn build(h: &Harness) -> Result<LearningGraph> {
    let artifacts = read_artifacts(h)?;
    let experiences = read_experiences(h)?;
    let pins: BTreeSet<String> = super::pins::read(h)?.ids.into_iter().collect();
    let mut graph = LearningGraph::default();
    for experience in &experiences.experiences {
        graph.nodes.push(GraphNode {
            id: experience.id.clone(),
            kind: "experience".to_owned(),
            label: experience.summary.clone(),
            state: Some(experience.kind.as_str().to_owned()),
            pinned: false,
        });
        for capability in &experience.selected_capabilities {
            let id = format!("cap:{capability}");
            if !graph.nodes.iter().any(|node| node.id == id) {
                graph.nodes.push(GraphNode {
                    id: id.clone(),
                    kind: "capability".to_owned(),
                    label: capability.clone(),
                    state: None,
                    pinned: false,
                });
            }
            graph.edges.push(GraphEdge {
                from: experience.id.clone(),
                to: id,
                relation: "experienced".to_owned(),
            });
        }
    }
    for artifact in &artifacts.artifacts {
        graph.nodes.push(GraphNode {
            id: artifact.id.clone(),
            kind: format!("artifact:{}", artifact.kind.as_str()),
            label: artifact.title.clone(),
            state: Some(artifact.state.as_str().to_owned()),
            pinned: pins.contains(&artifact.id),
        });
        for experience in &artifact.provenance.experience_ids {
            graph.edges.push(GraphEdge {
                from: artifact.id.clone(),
                to: experience.clone(),
                relation: "derived_from".to_owned(),
            });
        }
        for capability in &artifact.applicability.capability_ids {
            graph.edges.push(GraphEdge {
                from: artifact.id.clone(),
                to: format!("cap:{capability}"),
                relation: "applies_to".to_owned(),
            });
        }
        for previous in &artifact.supersedes {
            graph.edges.push(GraphEdge {
                from: artifact.id.clone(),
                to: previous.clone(),
                relation: "supersedes".to_owned(),
            });
        }
        if let Some(next) = &artifact.superseded_by {
            graph.edges.push(GraphEdge {
                from: artifact.id.clone(),
                to: next.clone(),
                relation: "superseded_by".to_owned(),
            });
        }
    }
    graph.nodes.sort_by(|left, right| left.id.cmp(&right.id));
    graph
        .edges
        .sort_by(|left, right| (&left.from, &left.to).cmp(&(&right.from, &right.to)));
    graph.edges.dedup();
    Ok(graph)
}

fn escape(label: &str) -> String {
    label
        .replace('"', "'")
        .replace(['\n', '\r'], " ")
        .chars()
        .take(80)
        .collect()
}

/// Render a Mermaid flowchart for terminals and the visualize skill.
pub fn render_mermaid(graph: &LearningGraph) -> String {
    let mut out = String::from("graph LR\n");
    for node in &graph.nodes {
        let state = node
            .state
            .as_deref()
            .map(|state| format!("<br/>{state}"))
            .unwrap_or_default();
        let pin = if node.pinned { "<br/>pinned" } else { "" };
        out.push_str(&format!(
            "  {}[\"{} {}{}\"]\n",
            mermaid_id(&node.id),
            escape(&node.label),
            state,
            pin
        ));
    }
    for edge in &graph.edges {
        out.push_str(&format!(
            "  {} -->|{}| {}\n",
            mermaid_id(&edge.from),
            edge.relation,
            mermaid_id(&edge.to)
        ));
    }
    out
}

fn mermaid_id(id: &str) -> String {
    id.chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect()
}
