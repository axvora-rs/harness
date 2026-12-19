//! Repository-local documentation RAG and full-text indexer.
//!
//! Indexes all markdown documentation across `docs/`, ADRs, architecture policies,
//! security standards, and requirements, enabling deterministic section-level
//! retrieval without remote LLMs or external vector databases.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::Result;

/// An indexed section of a documentation file.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DocSection {
    pub file_path: String,
    pub heading: String,
    pub level: u8,
    pub line_start: usize,
    pub line_end: usize,
    pub content: String,
    pub terms: BTreeSet<String>,
}

/// Inverted documentation index.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DocIndex {
    pub version: u32,
    pub generated_at: String,
    pub document_count: usize,
    pub section_count: usize,
    pub sections: Vec<DocSection>,
    pub term_postings: BTreeMap<String, Vec<usize>>,
}

/// A scored documentation match.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DocMatch {
    pub file_path: String,
    pub heading: String,
    pub line_start: usize,
    pub line_end: usize,
    pub score: f64,
    pub excerpt: String,
}

impl DocIndex {
    /// Save index to `.harness/context/index/doc_index.json`.
    pub fn save(&self, root: &Path) -> Result<()> {
        let index_dir = root.join(".harness/context/index");
        fs::create_dir_all(&index_dir)?;
        let path = index_dir.join("doc_index.json");
        let content = serde_json::to_string_pretty(self)?;
        fs::write(&path, content)?;
        Ok(())
    }

    /// Load index from disk if present.
    pub fn load(root: &Path) -> Result<Option<Self>> {
        let path = root.join(".harness/context/index/doc_index.json");
        if !path.is_file() {
            return Ok(None);
        }
        let content = fs::read_to_string(&path)?;
        let index: Self = serde_json::from_str(&content)?;
        Ok(Some(index))
    }

    /// BM25-inspired term frequency / inverse document frequency search across sections.
    pub fn search(&self, query: &str, limit: usize) -> Vec<DocMatch> {
        let query_terms: BTreeSet<String> = query
            .to_lowercase()
            .split_whitespace()
            .filter(|w| w.len() > 2)
            .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
            .filter(|w| !w.is_empty())
            .collect();

        if query_terms.is_empty() {
            return Vec::new();
        }

        let mut section_scores: BTreeMap<usize, f64> = BTreeMap::new();
        let total_sections = self.sections.len().max(1) as f64;

        for term in &query_terms {
            if let Some(postings) = self.term_postings.get(term) {
                let df = postings.len().max(1) as f64;
                let idf = (total_sections / df).ln() + 1.0;

                for &sec_idx in postings {
                    let sec = &self.sections[sec_idx];
                    let tf = count_term_in_str(&sec.content, term) as f64;
                    let heading_bonus = if sec.heading.to_lowercase().contains(term) {
                        2.5
                    } else {
                        1.0
                    };
                    let score = (tf * idf) * heading_bonus;
                    *section_scores.entry(sec_idx).or_insert(0.0) += score;
                }
            }
        }

        let mut matches: Vec<_> = section_scores
            .into_iter()
            .map(|(sec_idx, score)| {
                let sec = &self.sections[sec_idx];
                DocMatch {
                    file_path: sec.file_path.clone(),
                    heading: sec.heading.clone(),
                    line_start: sec.line_start,
                    line_end: sec.line_end,
                    score,
                    excerpt: create_excerpt(&sec.content, 240),
                }
            })
            .collect();

        matches.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        matches.into_iter().take(limit).collect()
    }
}

/// Build documentation index from `docs/` and root documentation files.
pub fn build_doc_index(root: &Path) -> Result<DocIndex> {
    let mut sections = Vec::new();
    let mut term_postings: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut doc_paths = Vec::new();

    // 1. Scan docs/ directory
    let docs_dir = root.join("docs");
    if docs_dir.is_dir() {
        collect_md_files(&docs_dir, &mut doc_paths)?;
    }

    // 2. Scan root files
    for root_file in [
        "README.md",
        "CONTRIBUTING.md",
        "SECURITY.md",
        "ROADMAP.md",
        "ARCHITECTURE.md",
    ] {
        let p = root.join(root_file);
        if p.is_file() {
            doc_paths.push(p);
        }
    }

    // 3. Scan .agents/policies
    let policies_dir = root.join(".agents/policies");
    if policies_dir.is_dir() {
        collect_md_files(&policies_dir, &mut doc_paths)?;
    }

    let document_count = doc_paths.len();

    // 4. Parse sections and populate term index
    for path in doc_paths {
        let rel_path = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");

        let content = match fs::read_to_string(&path) {
            Ok(c) => c,
            Err(_) => continue,
        };

        parse_doc_sections(&content, &rel_path, &mut sections);
    }

    for (idx, sec) in sections.iter().enumerate() {
        for term in &sec.terms {
            term_postings.entry(term.clone()).or_default().push(idx);
        }
    }

    let index = DocIndex {
        version: 1,
        generated_at: crate::store::now_rfc3339(),
        document_count,
        section_count: sections.len(),
        sections,
        term_postings,
    };

    index.save(root)?;
    Ok(index)
}

fn collect_md_files(dir: &Path, list: &mut Vec<PathBuf>) -> Result<()> {
    if dir
        .file_name()
        .is_some_and(|n| n == ".git" || n == "target")
    {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_md_files(&path, list)?;
        } else if path.extension().is_some_and(|e| e == "md" || e == "txt") {
            list.push(path);
        }
    }
    Ok(())
}

fn parse_doc_sections(content: &str, file_path: &str, sections: &mut Vec<DocSection>) {
    let mut current_heading = file_path.to_string();
    let mut current_level = 1;
    let mut current_lines = Vec::new();
    let mut line_start = 1;

    let lines: Vec<&str> = content.lines().collect();

    for (idx, &line) in lines.iter().enumerate() {
        let line_num = idx + 1;
        let trimmed = line.trim();

        if trimmed.starts_with('#') {
            let level = trimmed.chars().take_while(|&c| c == '#').count();
            if level <= 3 {
                // Flush previous section
                if !current_lines.is_empty() {
                    let sec_content = current_lines.join("\n");
                    let terms = extract_terms(&sec_content);
                    sections.push(DocSection {
                        file_path: file_path.to_string(),
                        heading: current_heading.clone(),
                        level: current_level,
                        line_start,
                        line_end: line_num.saturating_sub(1),
                        content: sec_content,
                        terms,
                    });
                    current_lines.clear();
                }

                current_heading = trimmed.trim_start_matches('#').trim().to_string();
                current_level = level as u8;
                line_start = line_num;
                continue;
            }
        }

        current_lines.push(line);
    }

    if !current_lines.is_empty() {
        let sec_content = current_lines.join("\n");
        let terms = extract_terms(&sec_content);
        sections.push(DocSection {
            file_path: file_path.to_string(),
            heading: current_heading,
            level: current_level,
            line_start,
            line_end: lines.len(),
            content: sec_content,
            terms,
        });
    }
}

fn extract_terms(text: &str) -> BTreeSet<String> {
    text.to_lowercase()
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
        .filter(|w| w.len() > 2)
        .collect()
}

fn count_term_in_str(text: &str, term: &str) -> usize {
    text.to_lowercase().matches(term).count()
}

fn create_excerpt(content: &str, max_chars: usize) -> String {
    let clean = content
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join(" ");

    if clean.chars().count() <= max_chars {
        clean
    } else {
        let mut ex = clean.chars().take(max_chars).collect::<String>();
        ex.push_str("...");
        ex
    }
}
