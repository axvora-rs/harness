//! Administrator policy can only restrict project grants.

use serde::Deserialize;

use crate::error::Result;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Tools {
    pub(super) allow: Option<Vec<String>>,
    #[serde(default)]
    pub(super) deny: Vec<String>,
}

#[cfg(unix)]
pub(super) fn load() -> Result<Tools> {
    use std::fs;
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    use crate::error::HarnessError;

    #[cfg(target_os = "macos")]
    let path = Path::new("/Library/Application Support/AXVORA/harness.toml");
    #[cfg(not(target_os = "macos"))]
    let path = Path::new("/etc/axvora/harness.toml");

    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Tools::default()),
        Err(error) => return Err(error.into()),
        Ok(_) => {}
    }
    for ancestor in path.ancestors() {
        let metadata = fs::symlink_metadata(ancestor)?;
        if metadata.file_type().is_symlink() || metadata.uid() != 0 || metadata.mode() & 0o022 != 0
        {
            return Err(HarnessError::Config(format!(
                "managed policy requires root ownership and no group or public write access: {}",
                ancestor.display()
            )));
        }
    }
    if !fs::metadata(path)?.is_file() {
        return Err(HarnessError::Config(
            "managed policy must be a regular file".to_owned(),
        ));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(65_537).read_to_end(&mut bytes)?;
    if bytes.len() > 65_536 {
        return Err(HarnessError::Config(
            "managed policy exceeds 64 KiB".to_owned(),
        ));
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Policy {
        #[serde(default)]
        mcp_tools: Tools,
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| HarnessError::Config("managed policy is not UTF-8".to_owned()))?;
    let policy: Policy = toml::from_str(text)
        .map_err(|_| HarnessError::Config("invalid managed MCP policy".to_owned()))?;
    Ok(policy.mcp_tools)
}

#[cfg(not(unix))]
pub(super) fn load() -> Result<Tools> {
    Ok(Tools::default())
}
