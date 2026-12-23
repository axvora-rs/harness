//! Validate ownership before removing plugin files.

use std::fs;
use std::path::Path;

use crate::error::{HarnessError, Result};

use super::{PLUGIN_ID, assets::OPENCODE_ASSETS, config, paths::VERSION_FILE};

pub fn validate(directory: &Path) -> Result<()> {
    let marker = directory.join(VERSION_FILE);
    let has_assets = OPENCODE_ASSETS
        .iter()
        .map(|asset| directory.join(asset.path).try_exists())
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .any(|exists| exists);
    if !marker.try_exists()? && !has_assets {
        return Ok(());
    }
    if config::read_json(&marker)?["id"] != PLUGIN_ID {
        return Err(HarnessError::Config(
            "plugin ownership is missing or invalid".to_owned(),
        ));
    }
    for asset in OPENCODE_ASSETS {
        let path = directory.join(asset.path);
        if path.try_exists()? && fs::read_to_string(&path)? != asset.content {
            return Err(HarnessError::Config(format!(
                "{} was modified; refusing to remove it",
                path.display()
            )));
        }
    }
    Ok(())
}
