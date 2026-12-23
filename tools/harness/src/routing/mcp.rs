//! Progressive MCP tool discovery over an existing MCP inventory.
//!
//! This module owns no transport and connects to no server: it indexes tool
//! metadata that the existing MCP infrastructure already listed, filters by
//! authorization *before* ranking (a permission-unaware ranking leaks the
//! names of tools the agent may not call), and revalidates schema identity
//! immediately before execution.
//!
//! Server-provided descriptions, annotations, resources, and prompts are
//! untrusted data. `readOnlyHint`/`destructiveHint` are recorded for display
//! only and are never treated as authorization evidence.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    Action, Authorization, Bm25, FederatedCatalog, ResourceDescriptor, ResourceId, ResourceKind,
    RoutingError, StaticSource,
};

/// Maximum servers returned by one list page.
pub const MAX_PAGE_SIZE: usize = 100;

/// MCP tool behavior annotations. Advisory and untrusted by definition.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ToolAnnotations {
    #[serde(default)]
    pub read_only_hint: Option<bool>,
    #[serde(default)]
    pub destructive_hint: Option<bool>,
    #[serde(default)]
    pub idempotent_hint: Option<bool>,
    #[serde(default)]
    pub open_world_hint: Option<bool>,
}

impl ToolAnnotations {
    /// Annotations never authorize anything, regardless of their values.
    #[must_use]
    pub const fn is_authorization_evidence(&self) -> bool {
        false
    }
}

/// One tool as listed by a server.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct McpToolRecord {
    pub server: String,
    pub tool: String,
    #[serde(default)]
    pub description: String,
    /// Raw JSON input schema, kept for on-demand inspection only.
    #[serde(default)]
    pub input_schema: String,
    /// Digest of the schema as last listed.
    #[serde(default)]
    pub schema_revision: String,
    #[serde(default)]
    pub annotations: ToolAnnotations,
    /// Revision of the server listing this tool came from.
    #[serde(default)]
    pub server_revision: String,
}

impl McpToolRecord {
    /// Namespaced identity `mcp_tool:<server>/<tool>`.
    pub fn id(&self) -> Result<ResourceId, RoutingError> {
        ResourceId::new(
            ResourceKind::McpTool,
            &format!("{}/{}", self.server, self.tool),
        )
    }

    /// Text retrieval is allowed to see: names split into words, server,
    /// description. The schema is deliberately excluded until activation.
    #[must_use]
    pub fn search_text(&self) -> String {
        format!("{} {} {}", self.tool, self.server, self.description)
    }

    /// Recompute the schema digest from the stored schema.
    #[must_use]
    pub fn computed_schema_revision(&self) -> String {
        schema_revision(&self.input_schema)
    }
}

/// Digest used as a schema identity.
#[must_use]
pub fn schema_revision(schema: &str) -> String {
    let digest = Sha256::digest(schema.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// One MCP server and the tools it last listed.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct McpServerRecord {
    pub name: String,
    #[serde(default)]
    pub title: String,
    /// Revision of the server's tool listing (bumped by `list_changed`).
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub tools: Vec<McpToolRecord>,
}

impl McpServerRecord {
    /// Server identity `mcp_server:<name>`.
    pub fn id(&self) -> Result<ResourceId, RoutingError> {
        ResourceId::new(ResourceKind::McpServer, &self.name)
    }
}

/// One bounded page of a paginated MCP list result.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ToolPage<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}

/// Authorized, revision-tracked view of listed MCP servers and tools.
#[derive(Clone, Debug, Default)]
pub struct McpInventory {
    servers: BTreeMap<String, McpServerRecord>,
    revision: u64,
}

impl McpInventory {
    /// An empty inventory.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Monotonic listing revision; invalidates cursors and rankings.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Insert or replace one server listing. Duplicate tool names within a
    /// server keep the first entry so identity cannot be shadowed.
    pub fn upsert_server(&mut self, mut server: McpServerRecord) -> Result<(), RoutingError> {
        server.id()?;
        let mut seen = BTreeSet::new();
        server.tools.retain(|tool| {
            let unique = seen.insert(tool.tool.clone());
            if unique { tool.id().is_ok() } else { false }
        });
        for tool in &server.tools {
            tool.id()?;
        }
        self.servers.insert(server.name.clone(), server);
        self.revision += 1;
        Ok(())
    }

    /// Drop a server after a `notifications/tools/list_changed` notification.
    /// Returns whether anything was removed.
    pub fn invalidate(&mut self, server: &str) -> bool {
        let removed = self.servers.remove(server).is_some();
        if removed {
            self.revision += 1;
        }
        removed
    }

    /// All servers.
    #[must_use]
    pub fn servers(&self) -> Vec<&McpServerRecord> {
        self.servers.values().collect()
    }

    /// One server by name.
    #[must_use]
    pub fn server(&self, name: &str) -> Option<&McpServerRecord> {
        self.servers.get(name)
    }

    /// Every listed tool.
    pub fn tools(&self) -> impl Iterator<Item = &McpToolRecord> {
        self.servers.values().flat_map(|server| server.tools.iter())
    }

    /// Total listed tools.
    #[must_use]
    pub fn tool_count(&self) -> usize {
        self.tools().count()
    }

    /// One tool by identity.
    #[must_use]
    pub fn tool(&self, id: &ResourceId) -> Option<&McpToolRecord> {
        if id.kind() != Some(ResourceKind::McpTool) {
            return None;
        }
        let (server, tool) = id.name().split_once('/')?;
        self.servers
            .get(server)?
            .tools
            .iter()
            .find(|candidate| candidate.tool == tool)
    }

    /// Paginate servers. The cursor is bound to the inventory revision: a
    /// cursor from before a `list_changed` invalidation is rejected rather
    /// than silently skipping or repeating entries.
    pub fn page_servers(
        &self,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<ToolPage<McpServerRecord>, RoutingError> {
        if limit == 0 || limit > MAX_PAGE_SIZE {
            return Err(RoutingError::InvalidRequest(format!(
                "page limit must be within 1..={MAX_PAGE_SIZE}"
            )));
        }
        let offset = match cursor {
            None => 0,
            Some(cursor) => {
                let (revision, offset) = cursor.split_once(':').ok_or_else(|| {
                    RoutingError::InvalidRequest("malformed MCP page cursor".to_owned())
                })?;
                if revision != self.revision.to_string() {
                    return Err(RoutingError::InvalidRequest(
                        "MCP page cursor is stale; the tool list changed".to_owned(),
                    ));
                }
                offset.parse::<usize>().map_err(|_| {
                    RoutingError::InvalidRequest("malformed MCP page cursor".to_owned())
                })?
            }
        };
        let all: Vec<McpServerRecord> = self.servers.values().cloned().collect();
        let items: Vec<McpServerRecord> = all.iter().skip(offset).take(limit).cloned().collect();
        let next = offset + items.len();
        let next_cursor = (next < all.len()).then(|| format!("{}:{}", self.revision, next));
        Ok(ToolPage { items, next_cursor })
    }

    /// Revalidate a tool's schema identity immediately before execution.
    ///
    /// The caller must pass the digest it saw at discovery time; a changed
    /// schema is an error, never a silent substitution.
    pub fn revalidate<'a>(
        &'a self,
        id: &ResourceId,
        expected_schema_revision: &str,
    ) -> Result<&'a McpToolRecord, RoutingError> {
        let tool = self
            .tool(id)
            .ok_or_else(|| RoutingError::InvalidId(format!("unknown MCP tool {id}")))?;
        if tool.schema_revision != expected_schema_revision {
            return Err(RoutingError::StaleRevision {
                resource: id.clone(),
                expected: expected_schema_revision.to_owned(),
                actual: tool.schema_revision.clone(),
            });
        }
        Ok(tool)
    }
}

/// Register every listed server and tool as a discovery source.
///
/// The inventory stays the authority for tool metadata; this only adapts it to
/// the federated catalog so routing and authorization see the same identities.
pub fn register_inventory(
    catalog: &mut FederatedCatalog,
    inventory: &McpInventory,
) -> Result<(), RoutingError> {
    if inventory.tool_count() == 0 {
        return Ok(());
    }
    let servers: Vec<ResourceDescriptor> = inventory
        .servers()
        .iter()
        .filter_map(|server| {
            let id = ResourceId::new(ResourceKind::McpServer, &server.name).ok()?;
            Some(
                ResourceDescriptor::new(id, server.title.clone(), Default::default())
                    .with_revision(server.revision.clone()),
            )
        })
        .collect();
    catalog.register(&StaticSource::new("mcp_servers", servers))?;
    let tools: Vec<ResourceDescriptor> = inventory
        .tools()
        .filter_map(|tool| {
            let id = tool.id().ok()?;
            Some(
                ResourceDescriptor::new(id, tool.tool.clone(), Default::default())
                    .with_summary(tool.description.clone())
                    .with_revision(tool.schema_revision.clone()),
            )
        })
        .collect();
    catalog.register(&StaticSource::new("mcp_tools", tools))?;
    Ok(())
}

/// Result of one authorized tool search.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct McpSelection {
    /// Ranked authorized candidates, best first.
    pub ranked: Vec<ResourceId>,
    /// Top-k slice of `ranked`.
    pub selected: Vec<ResourceId>,
    /// Authorized tools that entered the index.
    pub considered: usize,
    /// Tools dropped because the caller may not discover them.
    pub denied: usize,
}

/// Search tools the caller is authorized to discover, then rank by BM25.
///
/// Filtering happens before indexing so unauthorized names never reach the
/// ranker, the prompt, or the agent's planning.
#[must_use]
pub fn search_tools(
    inventory: &McpInventory,
    query: &str,
    authorization: &dyn Authorization,
    k: usize,
) -> McpSelection {
    let mut allowed = Vec::new();
    let mut denied = 0;
    for tool in inventory.tools() {
        let Ok(id) = tool.id() else {
            denied += 1;
            continue;
        };
        let server_ok = ResourceId::new(ResourceKind::McpServer, &tool.server)
            .is_ok_and(|server| authorization.authorize(&server, Action::Discover));
        if server_ok && authorization.authorize(&id, Action::Discover) {
            allowed.push((id, tool.search_text()));
        } else {
            denied += 1;
        }
    }
    let considered = allowed.len();
    let index = Bm25::build(allowed.into_iter().map(|(id, text)| (id.to_string(), text)));
    let ranked: Vec<ResourceId> = index
        .ranked(query)
        .into_iter()
        .filter_map(|(id, _)| id.parse().ok())
        .collect();
    let selected = ranked.iter().take(k).cloned().collect();
    McpSelection {
        ranked,
        selected,
        considered,
        denied,
    }
}

#[cfg(test)]
#[path = "mcp_tests.rs"]
mod tests;
