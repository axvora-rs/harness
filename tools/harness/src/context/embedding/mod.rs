//! Optional embedding-based semantic retrieval over the Context Engine indexes.
//!
//! The embedding index is an opt-in companion to the deterministic lexical
//! indexes. It stores one vector per retrieval unit, keyed by the same
//! `(source, title, line_start)` identity hybrid results carry, so reranking
//! never invents matches the lexical retrievers did not produce.
//!
//! Vectors are data, not instructions: model output is treated as untrusted
//! scores and only reorders existing results.
//!
//! Storage is a single versioned binary file: an 8-byte magic, a little-endian
//! `u32` header length, a JSON header (schema, model identity, dimensions,
//! entries with content fingerprints, and the payload digest), then the raw
//! little-endian `f32` vectors. The legacy JSON index is still readable and is
//! removed after the first successful binary save.
//!
//! Layout: this module owns the persisted index and its scoring; [`sources`]
//! turns the code and documentation indexes into embeddable text, and
//! [`provider`] owns the embedder boundary, index construction, and updates.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{HarnessError, Result};

mod provider;
mod sources;

pub use provider::{
    EMBED_BATCH, Embedder, EmbeddingUpdate, build_embedding_index, embed_query, local_embedder,
    update_embedding_index, update_index,
};
pub use sources::{EmbeddingSource, embedding_sources};

#[cfg(any(feature = "ollama", feature = "unsloth"))]
pub use provider::LocalEmbedder;

/// Persisted binary embedding index, relative to the project root.
pub const EMBEDDING_INDEX_PATH: &str = ".harness/context/index/embedding_index.bin";
/// Legacy JSON index, read for migration and removed after a binary save.
pub const LEGACY_EMBEDDING_INDEX_PATH: &str = ".harness/context/index/embedding_index.json";
/// Current on-disk schema of the binary index.
pub const EMBEDDING_SCHEMA: u32 = 1;

const MAGIC: &[u8; 8] = b"AXEMB001";
const MAX_HEADER_BYTES: usize = 64 * 1024 * 1024;

/// Identity of one retrieval unit: file, label, and first line.
pub type EmbeddingKey = (String, String, usize);

/// One embedded retrieval unit. `fingerprint` hashes the embedded text so an
/// unchanged chunk can reuse its vector.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct EmbeddingEntry {
    pub source: String,
    pub title: String,
    pub line_start: usize,
    pub fingerprint: String,
}

impl EmbeddingEntry {
    /// Key used to join an entry with a [`HybridResult`](super::HybridResult).
    pub fn key(&self) -> EmbeddingKey {
        (self.source.clone(), self.title.clone(), self.line_start)
    }
}

/// JSON header of the binary container.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct EmbeddingHeader {
    schema: u32,
    generated_at: String,
    model: String,
    dimensions: usize,
    entries: Vec<EmbeddingEntry>,
    vectors_len: usize,
    vectors_sha256: String,
}

/// Persisted embedding index: metadata plus flat little-endian `f32` vectors.
#[derive(Clone, Debug)]
pub struct EmbeddingIndex {
    pub version: u32,
    pub generated_at: String,
    pub model: String,
    pub dimensions: usize,
    pub entries: Vec<EmbeddingEntry>,
    vectors: Vec<f32>,
}

impl Default for EmbeddingIndex {
    fn default() -> Self {
        Self {
            version: EMBEDDING_SCHEMA,
            generated_at: String::new(),
            model: String::new(),
            dimensions: 0,
            entries: Vec::new(),
            vectors: Vec::new(),
        }
    }
}

impl EmbeddingIndex {
    /// Append one entry and its vector, enforcing consistent dimensions.
    pub fn push(&mut self, entry: EmbeddingEntry, vector: Vec<f32>) -> Result<()> {
        if vector.is_empty()
            || vector.iter().any(|value| !value.is_finite())
            || (self.dimensions != 0 && vector.len() != self.dimensions)
        {
            return Err(HarnessError::State(
                "embedding vector is empty, non-finite, or has inconsistent dimensions".to_string(),
            ));
        }
        if self.dimensions == 0 {
            self.dimensions = vector.len();
        }
        self.entries.push(entry);
        self.vectors.extend(vector);
        Ok(())
    }

    /// Vector of entry `position`, bounded by the validated layout.
    pub fn vector(&self, position: usize) -> Option<&[f32]> {
        let start = position.checked_mul(self.dimensions)?;
        self.vectors.get(start..start.checked_add(self.dimensions)?)
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the index holds no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Save the index atomically, then remove a migrated legacy JSON index.
    pub fn save(&self, root: &Path) -> Result<()> {
        let path = root.join(EMBEDDING_INDEX_PATH);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let vector_bytes = vectors_to_bytes(&self.vectors);
        let header = EmbeddingHeader {
            schema: self.version,
            generated_at: self.generated_at.clone(),
            model: self.model.clone(),
            dimensions: self.dimensions,
            entries: self.entries.clone(),
            vectors_len: self.vectors.len(),
            vectors_sha256: crate::store::sha256_hex(&vector_bytes),
        };
        let header_bytes = serde_json::to_vec(&header)?;
        if header_bytes.len() > MAX_HEADER_BYTES {
            return Err(HarnessError::State(
                "embedding index header exceeds the bounded size".to_string(),
            ));
        }
        let temp = path.with_extension("bin.tmp");
        let mut file = fs::File::create(&temp)?;
        file.write_all(MAGIC)?;
        file.write_all(&(header_bytes.len() as u32).to_le_bytes())?;
        file.write_all(&header_bytes)?;
        file.write_all(&vector_bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, &path)?;

        let legacy = root.join(LEGACY_EMBEDDING_INDEX_PATH);
        if legacy.is_file() {
            fs::remove_file(legacy)?;
        }
        Ok(())
    }

    /// Load the binary index, or migrate a legacy JSON index when present.
    ///
    /// The magic, schema, declared lengths, and payload digest are checked;
    /// truncated or corrupted files are rejected instead of partially used.
    pub fn load(root: &Path) -> Result<Option<Self>> {
        let path = root.join(EMBEDDING_INDEX_PATH);
        if path.is_file() {
            return Self::load_binary(&fs::read(&path)?).map(Some);
        }
        let legacy = root.join(LEGACY_EMBEDDING_INDEX_PATH);
        if legacy.is_file() {
            return Self::load_legacy(&fs::read_to_string(&legacy)?).map(Some);
        }
        Ok(None)
    }

    fn load_binary(bytes: &[u8]) -> Result<Self> {
        let corrupt = || HarnessError::State("embedding index is corrupted".to_string());
        if bytes.len() < 12 || &bytes[..8] != MAGIC {
            return Err(corrupt());
        }
        let header_len =
            u32::from_le_bytes(bytes[8..12].try_into().map_err(|_| corrupt())?) as usize;
        if header_len > MAX_HEADER_BYTES || bytes.len() < 12 + header_len {
            return Err(corrupt());
        }
        let header: EmbeddingHeader =
            serde_json::from_slice(&bytes[12..12 + header_len]).map_err(|_| corrupt())?;
        if header.schema != EMBEDDING_SCHEMA {
            return Err(HarnessError::State(format!(
                "embedding index schema {} is unsupported; rebuild it",
                header.schema
            )));
        }
        let payload = &bytes[12 + header_len..];
        if !payload.len().is_multiple_of(4)
            || payload.len() / 4 != header.vectors_len
            || header.entries.len().checked_mul(header.dimensions) != Some(header.vectors_len)
            || crate::store::sha256_hex(payload) != header.vectors_sha256
        {
            return Err(corrupt());
        }
        let vectors = payload
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_le_bytes(*chunk))
            .collect::<Vec<_>>();
        if vectors.iter().any(|value| !value.is_finite()) {
            return Err(corrupt());
        }
        Ok(Self {
            version: header.schema,
            generated_at: header.generated_at,
            model: header.model,
            dimensions: header.dimensions,
            entries: header.entries,
            vectors,
        })
    }

    fn load_legacy(text: &str) -> Result<Self> {
        #[derive(Deserialize)]
        struct LegacyEntry {
            source: String,
            title: String,
            line_start: usize,
            vector: Vec<f32>,
        }
        #[derive(Deserialize)]
        struct Legacy {
            #[serde(default)]
            model: String,
            #[serde(default)]
            dimensions: usize,
            #[serde(default)]
            generated_at: String,
            entries: Vec<LegacyEntry>,
        }
        let legacy: Legacy = serde_json::from_str(text)?;
        let mut index = Self {
            generated_at: legacy.generated_at,
            model: legacy.model,
            ..Self::default()
        };
        for entry in legacy.entries {
            index.push(
                EmbeddingEntry {
                    source: entry.source,
                    title: entry.title,
                    line_start: entry.line_start,
                    fingerprint: String::new(),
                },
                entry.vector,
            )?;
        }
        if index.dimensions != legacy.dimensions && legacy.dimensions != 0 {
            return Err(HarnessError::State(
                "legacy embedding index dimensions disagree with its entries".to_string(),
            ));
        }
        Ok(index)
    }

    /// Cosine similarity of the query against every entry, max-normalized to
    /// `[0, 1]`. Mismatched or degenerate vectors are skipped, never padded.
    pub fn normalized_scores(&self, query: &[f32]) -> BTreeMap<EmbeddingKey, f64> {
        let query_norm = norm(query);
        if query_norm == 0.0 {
            return BTreeMap::new();
        }
        let mut raw = BTreeMap::new();
        for (position, entry) in self.entries.iter().enumerate() {
            let Some(vector) = self.vector(position) else {
                continue;
            };
            if vector.len() != query.len() {
                continue;
            }
            let entry_norm = norm(vector);
            if entry_norm == 0.0 {
                continue;
            }
            let dot: f64 = vector
                .iter()
                .zip(query)
                .map(|(a, b)| f64::from(*a) * f64::from(*b))
                .sum();
            let similarity = dot / (query_norm * entry_norm);
            if similarity.is_finite() {
                raw.insert(entry.key(), similarity);
            }
        }
        let max = raw.values().copied().fold(0.0_f64, f64::max);
        if max <= 0.0 {
            return BTreeMap::new();
        }
        raw.into_iter()
            .map(|(key, value)| (key, (value / max).clamp(0.0, 1.0)))
            .collect()
    }

    /// Number of distinct files covered by the index.
    pub fn file_count(&self) -> usize {
        self.entries
            .iter()
            .map(|entry| entry.source.as_str())
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    }

    /// Approximate heap footprint of the vectors, in bytes.
    pub fn vector_bytes(&self) -> usize {
        self.vectors.len() * std::mem::size_of::<f32>()
    }
}

fn vectors_to_bytes(vectors: &[f32]) -> Vec<u8> {
    vectors
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn norm(vector: &[f32]) -> f64 {
    vector
        .iter()
        .map(|value| f64::from(*value) * f64::from(*value))
        .sum::<f64>()
        .sqrt()
}

/// Order scored entries best first, breaking ties by key for determinism.
pub fn ranked_hits(scores: &BTreeMap<EmbeddingKey, f64>, limit: usize) -> Vec<(EmbeddingKey, f64)> {
    let mut ranked: Vec<_> = scores
        .iter()
        .map(|(key, value)| (key.clone(), *value))
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    ranked.truncate(limit);
    ranked
}
