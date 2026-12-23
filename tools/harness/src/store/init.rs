/// Files created by `init`.
use std::fs;
use std::path::Path;

use crate::error::Result;
use crate::model::{
    BlockersFile, HarnessConfigFile, LessonsFile, SCHEMA, SkillLock, StateDocument, StateFile,
    TasksFile,
};

use super::time::now_rfc3339;
pub struct InitReport {
    pub created: Vec<String>,
    pub existing: Vec<String>,
}

/// Scaffold a harness directory without overwriting existing documents.
pub fn init(root: &Path) -> Result<InitReport> {
    let harness_dir = root.join(".harness");
    fs::create_dir_all(harness_dir.join("evidence"))?;
    fs::create_dir_all(harness_dir.join("evaluations"))?;
    fs::create_dir_all(harness_dir.join("learning").join("history"))?;
    fs::create_dir_all(harness_dir.join("learning").join("skill-backups"))?;

    let config = HarnessConfigFile::default();
    let now = now_rfc3339();
    let tasks = TasksFile {
        schema: SCHEMA,
        revision: 0,
        tasks: Vec::new(),
    };
    let state = StateDocument {
        core: StateFile {
            schema: SCHEMA,
            revision: 0,
            registry_hash: String::new(),
            registry_ids: Vec::new(),
            registry_entries: std::collections::BTreeMap::new(),
            session: None,
            sessions: std::collections::BTreeMap::new(),
            active_task: None,
            active_tasks: std::collections::BTreeMap::new(),
            tasks_completed_this_session: 0,
            completed_by_session: std::collections::BTreeMap::new(),
            last_command: None,
            updated_at: now.clone(),
        },
        collaboration: Default::default(),
        goals: Default::default(),
    };
    let blockers = BlockersFile {
        schema: SCHEMA,
        revision: 0,
        blockers: Vec::new(),
    };
    let lessons = LessonsFile {
        schema: SCHEMA,
        lessons: Vec::new(),
    };

    let mut report = InitReport {
        created: Vec::new(),
        existing: Vec::new(),
    };

    let config_text = toml::to_string_pretty(&config)?;
    create_if_missing(
        &harness_dir.join("config.toml"),
        config_text.as_bytes(),
        &mut report,
    )?;
    create_if_missing(
        &harness_dir.join("tasks.json"),
        serde_json::to_string_pretty(&tasks)?.as_bytes(),
        &mut report,
    )?;
    create_if_missing(
        &harness_dir.join("state.json"),
        serde_json::to_string_pretty(&state)?.as_bytes(),
        &mut report,
    )?;
    create_if_missing(
        &harness_dir.join("blockers.json"),
        serde_json::to_string_pretty(&blockers)?.as_bytes(),
        &mut report,
    )?;
    create_if_missing(
        &harness_dir.join("lessons.json"),
        serde_json::to_string_pretty(&lessons)?.as_bytes(),
        &mut report,
    )?;
    create_if_missing(
        &harness_dir.join("handoff.md"),
        b"# Session handoff\n\nNo session has recorded a handoff yet. Run `just harness-handoff`.\n",
        &mut report,
    )?;

    for name in [
        "requirements.toml",
        "quality-gates.toml",
        "capabilities.toml",
    ] {
        let path = harness_dir.join(name);
        if path.exists() {
            report.existing.push(name.to_owned());
        } else {
            let schema = format!("schema = {SCHEMA}\n");
            fs::write(&path, schema)?;
            report.created.push(name.to_owned());
        }
    }

    let skill_path = harness_dir.join("skill-lock.json");
    if skill_path.exists() {
        report.existing.push("skill-lock.json".to_owned());
    } else {
        let skills = SkillLock {
            schema: SCHEMA,
            skills: Vec::new(),
            routes: Vec::new(),
        };
        fs::write(&skill_path, serde_json::to_vec_pretty(&skills)?)?;
        report.created.push("skill-lock.json".to_owned());
    }

    Ok(report)
}

fn create_if_missing(path: &Path, bytes: &[u8], report: &mut InitReport) -> Result<()> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if path.exists() {
        report.existing.push(name);
    } else {
        fs::write(path, bytes)?;
        report.created.push(name);
    }
    Ok(())
}
