//! Deterministic parser for the documented business specification subset.
//!
//! The format is strict on purpose: an unsupported section or field is an
//! error with a line number instead of silently dropped business intent.

use std::fs;
use std::path::Path;

use crate::error::{HarnessError, Result};
use crate::model::{EvidenceLevel, Priority};

use super::{BusinessSpec, SpecRequirement};

/// Parse a specification file.
pub fn parse_file(path: &Path) -> Result<BusinessSpec> {
    let text = fs::read_to_string(path).map_err(|error| {
        HarnessError::Config(format!("cannot read {}: {error}", path.display()))
    })?;
    parse(&text, &path.display().to_string())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Preamble,
    Goal,
    Capabilities,
    Metadata,
    Description,
    Acceptance,
}

/// Parse specification text. `source` labels diagnostics.
pub fn parse(text: &str, source: &str) -> Result<BusinessSpec> {
    let mut title = String::new();
    let mut goal: Vec<String> = Vec::new();
    let mut capabilities: Vec<String> = Vec::new();
    let mut requirements: Vec<SpecRequirement> = Vec::new();
    let mut current: Option<SpecRequirement> = None;
    let mut section = Section::Preamble;
    let mut in_comment = false;

    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let stripped = strip_comment(raw, &mut in_comment);
        let trimmed = stripped.trim();
        if trimmed.is_empty() {
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix("### ") {
            if current.is_none() {
                return Err(error(source, line, "subsection outside a requirement"));
            }
            section = match rest.trim().to_ascii_lowercase().as_str() {
                "description" | "context" => Section::Description,
                "acceptance" | "acceptance criteria" => Section::Acceptance,
                other => {
                    return Err(error(
                        source,
                        line,
                        format!("unsupported requirement subsection '{other}'"),
                    ));
                }
            };
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix("## ") {
            finish(&mut current, &mut requirements);
            let heading = rest.trim();
            let lower = heading.to_ascii_lowercase();
            if lower == "goal" || lower == "goals" {
                section = Section::Goal;
            } else if lower == "capabilities" || lower == "capability" {
                section = Section::Capabilities;
            } else if lower.starts_with("requirement ") {
                let (id, name) =
                    parse_requirement_heading(source, line, &heading["requirement ".len()..])?;
                current = Some(SpecRequirement {
                    id,
                    title: name,
                    description: String::new(),
                    priority: Priority::default(),
                    tags: Vec::new(),
                    capabilities: Vec::new(),
                    dependencies: Vec::new(),
                    acceptance: Vec::new(),
                    implementation: Vec::new(),
                    gates: Vec::new(),
                    required_level: EvidenceLevel::default(),
                    line,
                });
                section = Section::Metadata;
            } else {
                return Err(error(
                    source,
                    line,
                    format!("unsupported section '{heading}'"),
                ));
            }
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix("# ") {
            if !title.is_empty() || !requirements.is_empty() || current.is_some() {
                return Err(error(source, line, "duplicate document title"));
            }
            title = strip_business_prefix(rest.trim()).to_owned();
            if title.is_empty() {
                return Err(error(source, line, "empty document title"));
            }
            section = Section::Preamble;
            continue;
        }

        match section {
            Section::Preamble => {
                return Err(error(
                    source,
                    line,
                    "content outside a section; start with '## Goal'",
                ));
            }
            Section::Goal => goal.push(trimmed.to_owned()),
            Section::Capabilities => {
                for capability in split_list(strip_bullet(trimmed)) {
                    push_unique(&mut capabilities, capability);
                }
            }
            Section::Metadata => {
                let requirement = current
                    .as_mut()
                    .ok_or_else(|| error(source, line, "metadata outside a requirement"))?;
                parse_metadata(source, line, trimmed, requirement)?;
            }
            Section::Description => {
                if let Some(requirement) = current.as_mut() {
                    if !requirement.description.is_empty() {
                        requirement.description.push(' ');
                    }
                    requirement.description.push_str(trimmed);
                }
            }
            Section::Acceptance => {
                let item = strip_bullet(trimmed);
                if item == trimmed {
                    return Err(error(
                        source,
                        line,
                        "acceptance criteria must be a '- ' bullet",
                    ));
                }
                if item.is_empty() {
                    return Err(error(source, line, "empty acceptance criterion"));
                }
                if let Some(requirement) = current.as_mut() {
                    requirement.acceptance.push(item.to_owned());
                }
            }
        }
    }

    if in_comment {
        return Err(error(
            source,
            text.lines().count().max(1),
            "unterminated HTML comment",
        ));
    }
    finish(&mut current, &mut requirements);

    Ok(BusinessSpec {
        title,
        goal: goal.join(" "),
        capabilities,
        requirements,
        source: source.to_owned(),
    })
}

fn finish(current: &mut Option<SpecRequirement>, requirements: &mut Vec<SpecRequirement>) {
    if let Some(requirement) = current.take() {
        requirements.push(requirement);
    }
}

fn parse_requirement_heading(source: &str, line: usize, rest: &str) -> Result<(String, String)> {
    let (id, title) = rest.split_once(':').ok_or_else(|| {
        error(
            source,
            line,
            "requirement heading must be 'Requirement <ID>: <title>'",
        )
    })?;
    let id = id.trim();
    let title = title.trim();
    if id.is_empty() || id.chars().any(char::is_whitespace) {
        return Err(error(
            source,
            line,
            "requirement id must be one non-empty token",
        ));
    }
    if title.is_empty() {
        return Err(error(source, line, "requirement title is empty"));
    }
    Ok((id.to_owned(), title.to_owned()))
}

fn parse_metadata(
    source: &str,
    line: usize,
    text: &str,
    requirement: &mut SpecRequirement,
) -> Result<()> {
    let (key, value) = text.split_once(':').ok_or_else(|| {
        error(
            source,
            line,
            "expected 'Key: value' in requirement metadata",
        )
    })?;
    let key = key.trim().to_ascii_lowercase();
    let value = value.trim();
    match key.as_str() {
        "priority" => {
            requirement.priority = parse_priority(value)
                .ok_or_else(|| error(source, line, format!("invalid priority '{value}'")))?;
        }
        "tags" => requirement.tags = split_list(value),
        "capabilities" => requirement.capabilities = split_list(value),
        "depends on" | "dependencies" | "depends" => {
            requirement.dependencies = split_list(value);
        }
        "gates" | "quality gates" => requirement.gates = split_list(value),
        "required level" | "evidence level" => {
            requirement.required_level = EvidenceLevel::parse(value)
                .ok_or_else(|| error(source, line, format!("invalid evidence level '{value}'")))?;
        }
        "implementation" | "files" => requirement.implementation = split_list(value),
        other => {
            return Err(error(
                source,
                line,
                format!("unsupported requirement field '{other}'"),
            ));
        }
    }
    Ok(())
}

fn parse_priority(value: &str) -> Option<Priority> {
    match value.trim().to_ascii_uppercase().as_str() {
        "P0" => Some(Priority::P0),
        "P1" => Some(Priority::P1),
        "P2" => Some(Priority::P2),
        "P3" => Some(Priority::P3),
        _ => None,
    }
}

fn split_list(value: &str) -> Vec<String> {
    let mut items = Vec::new();
    for item in value.split(',') {
        push_unique(&mut items, item.trim().to_owned());
    }
    items
}

fn push_unique(items: &mut Vec<String>, item: String) {
    if !item.is_empty() && !items.iter().any(|existing| existing == &item) {
        items.push(item);
    }
}

fn strip_bullet(text: &str) -> &str {
    text.strip_prefix("- ")
        .or_else(|| text.strip_prefix("* "))
        .unwrap_or(text)
        .trim()
}

fn strip_business_prefix(text: &str) -> &str {
    const PREFIX: &str = "business specification:";
    if text.to_ascii_lowercase().starts_with(PREFIX) {
        text[PREFIX.len()..].trim()
    } else {
        text
    }
}

fn strip_comment(line: &str, in_comment: &mut bool) -> String {
    let mut remaining = line;
    let mut out = String::new();
    loop {
        if *in_comment {
            match remaining.find("-->") {
                Some(position) => {
                    remaining = &remaining[position + 3..];
                    *in_comment = false;
                }
                None => return out,
            }
        } else {
            match remaining.find("<!--") {
                Some(position) => {
                    out.push_str(&remaining[..position]);
                    remaining = &remaining[position + 4..];
                    *in_comment = true;
                }
                None => {
                    out.push_str(remaining);
                    return out;
                }
            }
        }
    }
}

fn error(source: &str, line: usize, message: impl std::fmt::Display) -> HarnessError {
    HarnessError::Usage(format!("{source}:{line}: {message}"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::parse;
    use crate::model::{EvidenceLevel, Priority};

    const SPEC: &str = r#"
# Business specification: Invoice management

## Goal

Tenants can issue invoices.

## Capabilities

- tenancy
- persistence

## Requirement INV-001: Issue an invoice

Priority: P2
Tags: api, tenancy
Capabilities: tenancy
Depends on: INV-000
Gates: fmt, test
Required level: integration
Implementation: data/src/invoice.rs, runtime/src/api/invoice.rs

### Description

Create an invoice for the active tenant.

### Acceptance

- Invoice totals are computed server-side.
- Cross-tenant access is denied.
"#;

    #[test]
    fn parses_the_documented_subset() {
        let spec = parse(SPEC, "spec.md").expect("valid spec");
        assert_eq!(spec.title, "Invoice management");
        assert_eq!(spec.goal, "Tenants can issue invoices.");
        assert_eq!(spec.capabilities, ["tenancy", "persistence"]);
        let requirement = &spec.requirements[0];
        assert_eq!(requirement.id, "INV-001");
        assert_eq!(requirement.priority, Priority::P2);
        assert_eq!(requirement.required_level, EvidenceLevel::Integration);
        assert_eq!(requirement.acceptance.len(), 2);
        assert_eq!(requirement.dependencies, ["INV-000"]);
    }

    #[test]
    fn rejects_unknown_sections_and_fields() {
        let unknown_section = parse("# T\n\n## Architecture\n\n- anything\n", "s.md");
        assert!(unknown_section.is_err());

        let unknown_field = parse("# T\n\n## Requirement A: A\n\nOwner: someone\n", "s.md");
        assert!(unknown_field.is_err());
    }

    #[test]
    fn ignores_html_comments_across_lines() {
        let spec = parse(
            "# T\n<!-- hidden\nstill hidden -->\n## Goal\n\nVisible.\n",
            "s.md",
        )
        .expect("valid");
        assert_eq!(spec.goal, "Visible.");
    }
}
