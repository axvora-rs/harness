#![allow(clippy::expect_used)]

use super::{
    McpInventory, McpServerRecord, McpToolRecord, ToolAnnotations, schema_revision, search_tools,
};
use crate::routing::{AllowList, Authorization};

fn tool(server: &str, name: &str, description: &str) -> McpToolRecord {
    let input_schema = format!(r#"{{"type":"object","title":"{name}"}}"#);
    McpToolRecord {
        server: server.to_owned(),
        tool: name.to_owned(),
        description: description.to_owned(),
        schema_revision: schema_revision(&input_schema),
        input_schema,
        annotations: ToolAnnotations {
            read_only_hint: Some(false),
            destructive_hint: Some(true),
            ..ToolAnnotations::default()
        },
        server_revision: "r1".to_owned(),
    }
}

fn inventory() -> McpInventory {
    let mut inventory = McpInventory::new();
    inventory
        .upsert_server(McpServerRecord {
            name: "github".to_owned(),
            revision: "r1".to_owned(),
            tools: vec![
                tool("github", "create_issue", "Create a GitHub issue"),
                tool("github", "delete_repo", "Delete a repository"),
            ],
            ..McpServerRecord::default()
        })
        .expect("server");
    inventory
}

#[test]
fn authorization_is_applied_before_ranking() {
    let inventory = inventory();
    let allow = AllowList::new()
        .allow("mcp_server:github")
        .allow("mcp_tool:github/create_issue");
    let found = search_tools(&inventory, "create issue", &allow, 5);
    assert_eq!(found.considered, 1);
    assert_eq!(found.denied, 1);
    assert_eq!(found.selected.len(), 1);
    assert_eq!(found.selected[0].as_str(), "mcp_tool:github/create_issue");

    let denied = search_tools(&inventory, "delete repo", &AllowList::new(), 5);
    assert!(denied.selected.is_empty());
    assert_eq!(denied.considered, 0);
}

#[test]
fn annotations_never_authorize() {
    let annotations = ToolAnnotations {
        read_only_hint: Some(true),
        destructive_hint: Some(false),
        ..ToolAnnotations::default()
    };
    assert!(!annotations.is_authorization_evidence());
    let inventory = inventory();
    let allow = AllowList::new();
    assert!(!allow.authorize(
        &"mcp_tool:github/delete_repo".parse().expect("id"),
        crate::routing::Action::Execute
    ));
    assert!(
        search_tools(&inventory, "delete", &allow, 5)
            .selected
            .is_empty()
    );
}

#[test]
fn stale_schema_is_rejected_before_execution() {
    let inventory = inventory();
    let id: crate::routing::ResourceId = "mcp_tool:github/create_issue".parse().expect("id");
    let tool = inventory.tool(&id).expect("tool");
    assert!(inventory.revalidate(&id, &tool.schema_revision).is_ok());
    assert!(inventory.revalidate(&id, "stale").is_err());
}

#[test]
fn list_changed_invalidates_tools_and_cursors() {
    let mut inventory = inventory();
    let page = inventory.page_servers(None, 1).expect("page");
    assert!(page.next_cursor.is_none());
    assert!(inventory.invalidate("github"));
    assert_eq!(inventory.tool_count(), 0);
    assert!(inventory.page_servers(Some("0:0"), 1).is_err());
}
