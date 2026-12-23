//! Durable, bounded learning storage under `.harness/learning/`.
//!
//! Documents are written atomically with the harness writer, recovered from
//! their `.bak` sibling when the primary copy is corrupt, deduplicated by
//! fingerprint, and pruned by lifecycle priority so memory cannot grow
//! without bound.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::artifact::{ArtifactStore, KnowledgeArtifact};
use super::model::LEARNING_SCHEMA;
use super::record::Experience;
use crate::error::{HarnessError, Result};
use crate::store::{Harness, backup_path, now_rfc3339, parse_json_file, write_atomic};

/// Outcome of a deduplicated insert.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InsertOutcome {
    Created(String),
    Duplicate(String),
}

impl InsertOutcome {
    pub fn id(&self) -> &str {
        match self {
            Self::Created(id) | Self::Duplicate(id) => id,
        }
    }

    pub fn is_created(&self) -> bool {
        matches!(self, Self::Created(_))
    }
}

/// Persisted experience catalog.
#[derive(Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ExperienceStore {
    #[serde(default = "schema")]
    pub schema: u32,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub experiences: Vec<Experience>,
}

fn schema() -> u32 {
    LEARNING_SCHEMA
}

impl Default for ExperienceStore {
    fn default() -> Self {
        Self {
            schema: LEARNING_SCHEMA,
            revision: 0,
            updated_at: String::new(),
            experiences: Vec::new(),
        }
    }
}

impl ExperienceStore {
    pub fn by_id(&self, id: &str) -> Option<&Experience> {
        self.experiences
            .iter()
            .find(|experience| experience.id == id)
    }

    pub fn by_id_mut(&mut self, id: &str) -> Option<&mut Experience> {
        self.experiences
            .iter_mut()
            .find(|experience| experience.id == id)
    }

    pub fn by_fingerprint(&self, fingerprint: &str) -> Option<&Experience> {
        self.experiences
            .iter()
            .find(|experience| experience.fingerprint == fingerprint)
    }
}

/// Paths owned by the learning subsystem.
#[derive(Clone, Debug)]
pub struct LearningPaths {
    root: PathBuf,
}

impl LearningPaths {
    pub fn new(project_root: &Path) -> Self {
        Self {
            root: project_root.join(".harness").join("learning"),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.root
    }

    pub fn experiences(&self) -> PathBuf {
        self.root.join("experiences.json")
    }

    pub fn artifacts(&self) -> PathBuf {
        self.root.join("artifacts.json")
    }

    pub fn metrics(&self) -> PathBuf {
        self.root.join("metrics.json")
    }

    pub fn curator_state(&self) -> PathBuf {
        self.root.join("curator-state.json")
    }

    pub fn packs(&self) -> PathBuf {
        self.root.join("packs.json")
    }

    pub fn pins(&self) -> PathBuf {
        self.root.join("pins.json")
    }

    pub fn history_dir(&self, artifact_id: &str) -> PathBuf {
        self.root.join("history").join(safe_component(artifact_id))
    }

    pub fn skill_backups(&self) -> PathBuf {
        self.root.join("skill-backups")
    }
}

/// Restrict an id to one path component. Artifact ids are normally
/// `KB-...`, but a tampered store must not turn a history path into traversal.
fn safe_component(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "unknown".to_owned()
    } else {
        cleaned
    }
}

/// Create the learning directory layout. Idempotent.
pub fn init(project_root: &Path) -> Result<()> {
    let paths = LearningPaths::new(project_root);
    fs::create_dir_all(paths.dir())?;
    fs::create_dir_all(paths.dir().join("history"))?;
    fs::create_dir_all(paths.skill_backups())?;
    Ok(())
}

/// Read one JSON document, recovering from the atomic-write backup.
pub fn read_doc<T: DeserializeOwned + Default>(path: &Path) -> Result<T> {
    if !path.exists() {
        return Ok(T::default());
    }
    match parse_json_file(path) {
        Ok(value) => Ok(value),
        Err(primary) => {
            let backup = backup_path(path);
            match parse_json_file(&backup) {
                Ok(value) => {
                    write_atomic(path, &fs::read(&backup)?)?;
                    Ok(value)
                }
                Err(_) => Err(HarnessError::State(format!(
                    "{} is corrupted and no valid backup exists: {primary}",
                    path.display()
                ))),
            }
        }
    }
}

/// Write one JSON document atomically.
pub fn write_doc<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    write_atomic(path, &bytes)
}

pub fn read_experiences(h: &Harness) -> Result<ExperienceStore> {
    read_doc(&LearningPaths::new(h.root()).experiences())
}

pub fn write_experiences(h: &Harness, store: &mut ExperienceStore) -> Result<()> {
    store.revision = store.revision.saturating_add(1);
    store.updated_at = now_rfc3339();
    write_doc(&LearningPaths::new(h.root()).experiences(), store)
}

pub fn read_artifacts(h: &Harness) -> Result<ArtifactStore> {
    read_doc(&LearningPaths::new(h.root()).artifacts())
}

pub fn write_artifacts(h: &Harness, store: &mut ArtifactStore) -> Result<()> {
    store.revision = store.revision.saturating_add(1);
    store.updated_at = now_rfc3339();
    write_doc(&LearningPaths::new(h.root()).artifacts(), store)
}

/// Insert an experience, deduplicated by fingerprint and bounded by config.
pub fn insert_experience(h: &Harness, experience: Experience) -> Result<InsertOutcome> {
    let config = &h.config_file.learning;
    config.validate()?;
    let mut store = read_experiences(h)?;
    if let Some(existing) = store.by_fingerprint(&experience.fingerprint) {
        return Ok(InsertOutcome::Duplicate(existing.id.clone()));
    }
    let mut experience = experience;
    experience.id = unique_id(&experience.id, |id| store.by_id(id).is_some());
    let id = experience.id.clone();
    store.experiences.push(experience);
    super::retention::prune_experiences(&mut store, config.max_experiences)?;
    write_experiences(h, &mut store)?;
    Ok(InsertOutcome::Created(id))
}

/// Insert an artifact, deduplicated by fingerprint and bounded by config.
pub fn insert_artifact(h: &Harness, artifact: KnowledgeArtifact) -> Result<InsertOutcome> {
    let outcome = insert_artifacts(h, vec![artifact])?.pop();
    outcome.ok_or_else(|| HarnessError::State("no artifact insert outcome".to_owned()))
}

/// Insert a batch with one store read and one atomic write. Used by pack
/// import so a 500-artifact pack does not rewrite and fsync the catalog 500
/// times while holding the harness lock.
pub fn insert_artifacts(
    h: &Harness,
    artifacts: Vec<KnowledgeArtifact>,
) -> Result<Vec<InsertOutcome>> {
    let config = &h.config_file.learning;
    config.validate()?;
    let mut store = read_artifacts(h)?;
    let mut outcomes = Vec::with_capacity(artifacts.len());
    for artifact in artifacts {
        if let Some(existing) = store
            .artifacts
            .iter()
            .find(|existing| existing.fingerprint == artifact.fingerprint)
            && !existing.state.is_terminal()
        {
            outcomes.push(InsertOutcome::Duplicate(existing.id.clone()));
            continue;
        }
        let mut artifact = artifact;
        artifact.id = unique_id(&artifact.id, |id| store.by_id(id).is_some());
        outcomes.push(InsertOutcome::Created(artifact.id.clone()));
        store.artifacts.push(artifact);
    }
    super::retention::prune_artifacts(h, &mut store, config.max_artifacts)?;
    write_artifacts(h, &mut store)?;
    Ok(outcomes)
}

/// Snapshot an artifact revision before mutating it.
pub fn write_history(h: &Harness, artifact: &KnowledgeArtifact) -> Result<PathBuf> {
    let dir = LearningPaths::new(h.root()).history_dir(&artifact.id);
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("rev-{}.json", artifact.revision));
    if !path.exists() {
        write_doc(&path, artifact)?;
    }
    prune_history(h, &artifact.id)?;
    Ok(path)
}

fn prune_history(h: &Harness, artifact_id: &str) -> Result<()> {
    let dir = LearningPaths::new(h.root()).history_dir(artifact_id);
    if !dir.is_dir() {
        return Ok(());
    }
    let keep = h.config_file.learning.curator_max_history;
    let mut revisions: Vec<(u64, PathBuf)> = fs::read_dir(&dir)?
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let path = entry.path();
            let revision = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .and_then(|stem| stem.strip_prefix("rev-"))
                .and_then(|revision| revision.parse::<u64>().ok())?;
            Some((revision, path))
        })
        .collect();
    revisions.sort_by_key(|(revision, _)| std::cmp::Reverse(*revision));
    for (_, path) in revisions.into_iter().skip(keep) {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub fn read_history(h: &Harness, artifact_id: &str, revision: u64) -> Result<KnowledgeArtifact> {
    let path = LearningPaths::new(h.root())
        .history_dir(artifact_id)
        .join(format!("rev-{revision}.json"));
    if !path.exists() {
        return Err(HarnessError::Usage(format!(
            "no history for artifact {artifact_id} revision {revision}"
        )));
    }
    let text = fs::read_to_string(&path)?;
    serde_json::from_str(&text).map_err(HarnessError::from)
}

fn unique_id(base: &str, exists: impl Fn(&str) -> bool) -> String {
    if !exists(base) {
        return base.to_owned();
    }
    let mut suffix = 2_u32;
    loop {
        let candidate = format!("{base}-{suffix}");
        if !exists(&candidate) {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

/// Stable id from a timestamp, prefix, and fingerprint, with collision suffix.
pub fn new_id(prefix: &str, fingerprint: &str, existing: impl Fn(&str) -> bool) -> String {
    let stamp: String = now_rfc3339()
        .chars()
        .filter(char::is_ascii_digit)
        .take(14)
        .collect();
    let short = fingerprint.chars().take(8).collect::<String>();
    let base = format!("{prefix}-{stamp}-{short}");
    let mut id = base.clone();
    let mut suffix = 2_u32;
    while existing(&id) {
        id = format!("{base}-{suffix}");
        suffix = suffix.saturating_add(1);
    }
    id
}
