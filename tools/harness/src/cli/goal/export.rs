//! Prompt export and provenance listing commands.

use std::path::Path;

use crate::error::Result;
use crate::goal;
use crate::store::Harness;

use super::print_json;

/// Compose a validated continuation prompt and export it.
pub(super) fn prompt(h: &Harness, id: &str, out: Option<&Path>, json: bool) -> Result<()> {
    let prompt = goal::compose_validated(h, id)?;
    if json {
        return print_json(&prompt);
    }
    match out {
        Some(path) => {
            std::fs::write(path, &prompt.text)?;
            println!(
                "wrote {} ({} chars)",
                path.display(),
                prompt.text.chars().count()
            );
        }
        None => print!("{}", prompt.text),
    }
    Ok(())
}

/// List persisted prompt provenance.
pub(super) fn prompts(h: &Harness, id: &str, json: bool) -> Result<()> {
    let goal = goal::show(h, id)?;
    if json {
        return print_json(&goal.prompts);
    }
    super::render::prompts(&goal.prompts);
    Ok(())
}
