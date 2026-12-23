//! Embedder boundary, index construction, and content-addressed updates.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::error::{HarnessError, Result};

use super::{
    EmbeddingEntry, EmbeddingIndex, EmbeddingKey, EmbeddingSource, sources::embedding_sources,
};

/// Maximum texts sent to the embedder in one request.
pub const EMBED_BATCH: usize = 8;

/// Outcome of an incremental embedding index update.
#[derive(Clone, Debug)]
pub struct EmbeddingUpdate {
    pub index: EmbeddingIndex,
    pub reused: usize,
    pub embedded: usize,
    pub removed: usize,
    pub model_changed: bool,
}

impl EmbeddingUpdate {
    /// Whether the index content differs from the previously loaded one.
    pub fn changed(&self) -> bool {
        self.embedded > 0 || self.removed > 0 || self.model_changed
    }
}

impl std::fmt::Display for EmbeddingUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Embedding index: {} entries from {} files ({} dims, {})",
            self.index.len(),
            self.index.file_count(),
            self.index.dimensions,
            self.index.model
        )?;
        write!(
            f,
            ": {} reused, {} embedded, {} removed",
            self.reused, self.embedded, self.removed
        )
    }
}

/// Embedder used to build or query the index. Implementations must return one
/// finite, non-empty vector per input text.
pub trait Embedder {
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>>;

    /// Provider model id, when known, so queries can verify the index identity.
    fn model(&self) -> Option<&str> {
        None
    }
}

/// Embed every source in bounded batches and validate the response shape.
pub fn build_embedding_index(
    embedder: &dyn Embedder,
    model: &str,
    sources: &[EmbeddingSource],
) -> Result<EmbeddingIndex> {
    let mut index = EmbeddingIndex {
        generated_at: crate::store::now_rfc3339(),
        model: model.to_string(),
        ..EmbeddingIndex::default()
    };
    for batch in sources.chunks(EMBED_BATCH) {
        let texts: Vec<String> = batch.iter().map(|source| source.text.clone()).collect();
        let vectors = embedder.embed(&texts)?;
        if vectors.len() != batch.len() {
            return Err(HarnessError::State(format!(
                "embedder returned {} vectors for {} inputs",
                vectors.len(),
                batch.len()
            )));
        }
        for (source, vector) in batch.iter().zip(vectors) {
            index.push(entry_for(source), vector)?;
        }
    }
    Ok(index)
}

/// Update the index from the current code and documentation indexes.
///
/// A vector is reused only when its key, embedded-text fingerprint, and model
/// all still match. Changed or new chunks are embedded in bounded batches,
/// deleted chunks are dropped, and nothing is written when nothing changed.
/// A model change never mixes vectors from two models: everything is rebuilt.
pub fn update_embedding_index(
    root: &Path,
    model: &str,
    max_chars: usize,
) -> Result<EmbeddingUpdate> {
    let semantic = crate::context::SemanticIndex::load(root)?;
    let docs = crate::context::DocIndex::load(root)?;
    let sources = embedding_sources(semantic.as_ref(), docs.as_ref(), max_chars);
    let existing = EmbeddingIndex::load(root)?;
    let embedder = local_embedder(model)?;
    let update = update_index(embedder.as_ref(), model, &sources, existing.as_ref())?;
    if update.changed() || (existing.is_none() && !update.index.is_empty()) {
        update.index.save(root)?;
    }
    Ok(update)
}

/// Pure update: reuse matching vectors, embed the rest, drop deleted keys.
pub fn update_index(
    embedder: &dyn Embedder,
    model: &str,
    sources: &[EmbeddingSource],
    existing: Option<&EmbeddingIndex>,
) -> Result<EmbeddingUpdate> {
    let model_changed =
        existing.is_some_and(|index| !index.model.is_empty() && index.model != model);

    let mut reusable: BTreeMap<EmbeddingKey, (String, Vec<f32>)> = BTreeMap::new();
    if !model_changed && let Some(index) = existing {
        for (position, entry) in index.entries.iter().enumerate() {
            if let Some(vector) = index.vector(position) {
                reusable.insert(entry.key(), (entry.fingerprint.clone(), vector.to_vec()));
            }
        }
    }
    let source_keys: BTreeSet<EmbeddingKey> = sources.iter().map(EmbeddingSource::key).collect();
    let removed = existing.map_or(0, |index| {
        index
            .entries
            .iter()
            .filter(|entry| !source_keys.contains(&entry.key()))
            .count()
    });

    let mut plan: Vec<Option<(String, Vec<f32>)>> = vec![None; sources.len()];
    let mut pending: Vec<(usize, String, String)> = Vec::new();
    let mut reused = 0;
    for (position, source) in sources.iter().enumerate() {
        let fingerprint = crate::store::sha256_hex(source.text.as_bytes());
        match reusable.remove(&source.key()) {
            Some((old, vector)) if old == fingerprint => {
                plan[position] = Some((fingerprint, vector));
                reused += 1;
            }
            _ => pending.push((position, source.text.clone(), fingerprint)),
        }
    }

    let mut embedded = 0;
    for batch in pending.chunks(EMBED_BATCH) {
        let texts: Vec<String> = batch.iter().map(|(_, text, _)| text.clone()).collect();
        let vectors = embedder.embed(&texts)?;
        if vectors.len() != batch.len() {
            return Err(HarnessError::State(format!(
                "embedder returned {} vectors for {} inputs",
                vectors.len(),
                batch.len()
            )));
        }
        for ((position, _, fingerprint), vector) in batch.iter().zip(vectors) {
            plan[*position] = Some((fingerprint.clone(), vector));
            embedded += 1;
        }
    }

    if embedded == 0
        && removed == 0
        && !model_changed
        && let Some(index) = existing
    {
        return Ok(EmbeddingUpdate {
            index: index.clone(),
            reused,
            embedded,
            removed,
            model_changed,
        });
    }

    let mut index = EmbeddingIndex {
        generated_at: crate::store::now_rfc3339(),
        model: model.to_string(),
        ..EmbeddingIndex::default()
    };
    for (position, source) in sources.iter().enumerate() {
        let (fingerprint, vector) = plan[position]
            .take()
            .ok_or_else(|| HarnessError::State("embedding plan is incomplete".to_string()))?;
        let entry = EmbeddingEntry {
            fingerprint,
            ..entry_for(source)
        };
        index.push(entry, vector)?;
    }
    Ok(EmbeddingUpdate {
        index,
        reused,
        embedded,
        removed,
        model_changed,
    })
}

fn entry_for(source: &EmbeddingSource) -> EmbeddingEntry {
    EmbeddingEntry {
        source: source.source.clone(),
        title: source.title.clone(),
        line_start: source.line_start,
        fingerprint: String::new(),
    }
}

/// Embed a query and verify it belongs to the index's model and dimensions.
pub fn embed_query(
    embedder: &dyn Embedder,
    query: &str,
    index: &EmbeddingIndex,
) -> Result<Vec<f32>> {
    if let (Some(configured), false) = (embedder.model(), index.model.is_empty()) {
        if configured != index.model {
            return Err(HarnessError::State(format!(
                "embedding model {configured} does not match the index model {}",
                index.model
            )));
        }
    }
    let mut vectors = embedder.embed(&[query.to_string()])?;
    if vectors.len() != 1 {
        return Err(HarnessError::State(
            "embedder did not return exactly one query vector".to_string(),
        ));
    }
    let vector = vectors.remove(0);
    if vector.is_empty() || vector.iter().any(|value| !value.is_finite()) {
        return Err(HarnessError::State(
            "embedder returned an empty or non-finite query vector".to_string(),
        ));
    }
    if index.dimensions != 0 && vector.len() != index.dimensions {
        return Err(HarnessError::State(format!(
            "query vector has {} dimensions but the index has {}",
            vector.len(),
            index.dimensions
        )));
    }
    Ok(vector)
}

/// Construct the configured local embedder.
///
/// Without the `ollama`/`unsloth` feature the harness stays independent of
/// model services, so semantic retrieval is reported as unavailable instead of
/// being silently disabled.
pub fn local_embedder(model: &str) -> Result<Box<dyn Embedder>> {
    #[cfg(any(feature = "ollama", feature = "unsloth"))]
    {
        Ok(Box::new(LocalEmbedder::new(model)?))
    }
    #[cfg(not(any(feature = "ollama", feature = "unsloth")))]
    {
        let _ = model;
        Err(HarnessError::Config(
            "semantic retrieval requires a build with the `ollama` feature".to_string(),
        ))
    }
}

/// Loopback Ollama embedder backed by the shared inference client.
#[cfg(any(feature = "ollama", feature = "unsloth"))]
pub struct LocalEmbedder {
    client: crate::inference::InferenceClient,
    model: String,
}

#[cfg(any(feature = "ollama", feature = "unsloth"))]
impl LocalEmbedder {
    /// Create an embedder for an installed local model id.
    pub fn new(model: &str) -> Result<Self> {
        if model.trim().is_empty() {
            return Err(HarnessError::Config(
                "embedding model id must not be empty".to_string(),
            ));
        }
        let client =
            crate::inference::InferenceClient::new(crate::inference::InferenceConfig::default())
                .map_err(|error| HarnessError::Config(format!("local embedder: {error}")))?;
        Ok(Self {
            client,
            model: model.to_string(),
        })
    }
}

#[cfg(any(feature = "ollama", feature = "unsloth"))]
impl Embedder for LocalEmbedder {
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        let response = self
            .client
            .embed(&crate::inference::EmbedRequest {
                model: self.model.clone(),
                input: texts.to_vec(),
                truncate: false,
            })
            .map_err(|error| HarnessError::State(format!("local embedder: {error}")))?;
        Ok(response.embeddings)
    }

    fn model(&self) -> Option<&str> {
        Some(&self.model)
    }
}
