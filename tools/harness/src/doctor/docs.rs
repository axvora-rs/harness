//! Documentation link integrity.

use std::fs;
use std::path::Path;

use crate::store::Harness;

use super::{DoctorReport, Severity};

/// Check the documentation index and every harness document for broken
/// relative links.
pub(super) fn check(h: &Harness, report: &mut DoctorReport) {
    check_doc_links(h.root(), &h.root.join("docs/index.md"), report);
    let harness_docs = h.root.join("docs/harness");
    if harness_docs.is_dir()
        && let Ok(entries) = fs::read_dir(&harness_docs)
    {
        for entry in entries.flatten() {
            if entry
                .path()
                .extension()
                .and_then(|extension| extension.to_str())
                == Some("md")
            {
                check_doc_links(h.root(), &entry.path(), report);
            }
        }
    }
}

fn check_doc_links(root: &Path, file: &Path, report: &mut DoctorReport) {
    let Ok(text) = fs::read_to_string(file) else {
        return;
    };
    let base = file.parent().unwrap_or(root);
    for target in markdown_links(&text) {
        if target.starts_with("http://")
            || target.starts_with("https://")
            || target.starts_with("mailto:")
            || target.starts_with('#')
        {
            continue;
        }
        let cleaned = target.split('#').next().unwrap_or(&target);
        if cleaned.is_empty() {
            continue;
        }
        let resolved = base.join(cleaned);
        if !resolved.exists() {
            let relative_file = file
                .strip_prefix(root)
                .map(|path| path.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| file.to_string_lossy().into_owned());
            report.push(
                Severity::Error,
                "docs",
                format!("{relative_file} links to missing {cleaned}"),
            );
        }
    }
}

/// Extract markdown link targets (not images).
pub fn markdown_links(text: &str) -> Vec<String> {
    let mut links = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("](") {
        rest = &rest[start + 2..];
        if let Some(end) = rest.find(')') {
            let target = rest[..end].trim();
            links.push(target.to_owned());
            rest = &rest[end + 1..];
        }
    }
    links
}
