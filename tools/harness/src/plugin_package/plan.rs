//! Build the complete installation in memory before changing project files.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{HarnessError, Result};

use super::{
    Client, OPENCODE_ASSETS, UninstallReport, VERSION_FILE, assets, config, ownership, paths,
    transaction,
};

pub(super) struct Plan {
    pub config: Option<Vec<u8>>,
    pub files: Vec<(PathBuf, Option<Vec<u8>>)>,
}

pub(super) fn build(root: &Path, client: Client, config_path: &Path, force: bool) -> Result<Plan> {
    match client {
        Client::Opencode => {
            let directory = paths::plugin_dir(root);
            let mut document = config::read_json(config_path)?;
            let relative = config::relative_plugin_path(config_path, &directory);
            config::merge_opencode(&mut document, &relative, force)?;
            let mut files = Vec::new();
            for asset in OPENCODE_ASSETS {
                let path = directory.join(asset.path);
                if !force && path.try_exists()? && fs::read(&path)? != asset.content.as_bytes() {
                    return Err(HarnessError::Config(format!(
                        "{} differs; review it or rerun with --force",
                        path.display()
                    )));
                }
                files.push((path, Some(asset.content.as_bytes().to_vec())));
            }
            files.push((
                directory.join(VERSION_FILE),
                Some(assets::owned_manifest().into_bytes()),
            ));
            Ok(Plan {
                config: Some(config::json_bytes(&document)?),
                files,
            })
        }
        Client::Codex => {
            let text = config::merge_codex_toml(&config::read_text(config_path)?, force)?;
            let path = paths::codex_hooks(root);
            paths::ensure_no_symlink(root, &path)?;
            let mut hooks = config::read_json(&path)?;
            config::merge_codex_hooks(&mut hooks)?;
            Ok(Plan {
                config: Some(text.into_bytes()),
                files: vec![(path, Some(config::json_bytes(&hooks)?))],
            })
        }
    }
}

impl Plan {
    pub fn unchanged(&self, originals: &transaction::Originals) -> bool {
        let hash = |bytes: &Option<Vec<u8>>| bytes.as_deref().map(crate::store::sha256_hex);
        hash(&self.config) == originals.0
            && self.files.len() == originals.1.len()
            && self
                .files
                .iter()
                .zip(&originals.1)
                .all(|((_, bytes), original)| hash(bytes) == *original)
    }
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn uninstall(
    root: &Path,
    client: Client,
    config_path: &Path,
) -> Result<(Plan, UninstallReport)> {
    let managed = paths::managed_files(root, client);
    for path in managed.iter().map(PathBuf::as_path).chain([config_path]) {
        paths::ensure_no_symlink(root, path)?;
    }
    let old_config = read_optional(config_path)?;
    let mut files = Vec::new();
    let mut removed = Vec::new();
    let new_config = match client {
        Client::Opencode => {
            let directory = paths::plugin_dir(root);
            ownership::validate(&directory)?;
            let mut document = config::read_json(config_path)?;
            let relative = config::relative_plugin_path(config_path, &directory);
            let changed = config::remove_opencode(&mut document, &relative);
            for path in managed {
                if path.try_exists()? {
                    removed.push(path.clone());
                }
                files.push((path, None));
            }
            if changed {
                Some(config::json_bytes(&document)?)
            } else {
                old_config.clone()
            }
        }
        Client::Codex => {
            let text = config::read_text(config_path)?;
            let updated = config::remove_codex_toml(&text);
            let path = paths::codex_hooks(root);
            let old_hooks = read_optional(&path)?;
            let mut hooks = config::read_json(&path)?;
            let changed = config::remove_codex_hooks(&mut hooks);
            let new_hooks = if changed {
                removed.push(path.clone());
                Some(config::json_bytes(&hooks)?)
            } else {
                old_hooks
            };
            files.push((path, new_hooks));
            if updated != text {
                Some(updated.into_bytes())
            } else {
                old_config.clone()
            }
        }
    };
    let report = UninstallReport {
        client,
        removed,
        config: config_path.to_path_buf(),
        config_changed: new_config != old_config,
    };
    Ok((
        Plan {
            config: new_config,
            files,
        },
        report,
    ))
}
