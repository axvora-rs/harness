//! CLI adapter for pins and the learning graph.

use super::args::GraphFormatArg;
use super::{Harness, Result, print_json};
use crate::learning::learning_graph::{GraphFormat, build, render_mermaid};
use crate::learning::pins;

pub(super) fn pin_command(h: &Harness, id: &str, off: bool, json: bool) -> Result<()> {
    let changed = pins::set(h, id, !off)?;
    if json {
        print_json(&serde_json::json!({
            "id": id,
            "pinned": !off,
            "changed": changed,
        }))
    } else {
        println!(
            "{id} {}{}",
            if off { "unpinned" } else { "pinned" },
            if changed { "" } else { " (unchanged)" }
        );
        Ok(())
    }
}

pub(super) fn graph_command(h: &Harness, format: GraphFormatArg, json: bool) -> Result<()> {
    let graph = build(h)?;
    match format {
        GraphFormatArg::Json => {
            if json {
                print_json(&graph)
            } else {
                println!("{} nodes, {} edges", graph.nodes.len(), graph.edges.len());
                for node in &graph.nodes {
                    println!(
                        "  {} [{}]{}",
                        node.id,
                        node.kind,
                        if node.pinned { " pinned" } else { "" }
                    );
                }
                Ok(())
            }
        }
        GraphFormatArg::Mermaid => {
            let rendered = render_mermaid(&graph);
            if json {
                print_json(&serde_json::json!({ "mermaid": rendered }))
            } else {
                println!("{rendered}");
                Ok(())
            }
        }
    }
}

impl From<GraphFormatArg> for GraphFormat {
    fn from(value: GraphFormatArg) -> Self {
        match value {
            GraphFormatArg::Json => Self::Json,
            GraphFormatArg::Mermaid => Self::Mermaid,
        }
    }
}
