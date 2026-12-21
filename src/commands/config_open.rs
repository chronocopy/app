//! `config path`, `config edit` and `config reveal`: find the config file, change it, or show it in Finder.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::Serialize;

use super::report;
use crate::infra::{
    config::{self, Config},
    open,
};

/// Where the config file is, for `config path` and `config reveal`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigPathReport {
    pub path: String,
    /// Whether the file is there.
    pub exists: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigEditReport {
    pub path: String,
    /// The editor command that was run.
    pub editor: String,
    /// Problems the config has after the edit.
    pub warnings: Vec<String>,
}

report!(ConfigPathReport => "chronocopy.config-path/1", ConfigEditReport => "chronocopy.config-edit/1");

fn absolute(path: &Path) -> Result<PathBuf> {
    std::path::absolute(path).context("invalid config path")
}

/// The absolute path, once it is known that the file is there.
fn existing(path: &Path) -> Result<PathBuf> {
    let path = absolute(path)?;
    if !path.is_file() {
        bail!(config::missing(&path));
    }
    Ok(path)
}

pub fn path(path: &Path) -> Result<ConfigPathReport> {
    let path = absolute(path)?;
    Ok(ConfigPathReport { exists: path.is_file(), path: path.display().to_string(), warnings: vec![] })
}

pub fn reveal(path: &Path) -> Result<ConfigPathReport> {
    let path = existing(path)?;
    open::reveal(&path)?;
    Ok(ConfigPathReport { exists: true, path: path.display().to_string(), warnings: vec![] })
}

pub fn edit(path: &Path, editor: Option<&str>) -> Result<ConfigEditReport> {
    let path = existing(path)?;
    let editor = open::edit(&path, editor)?;
    // A mistake made just now is easiest to fix right now.
    let warnings = match Config::load(&path) {
        Ok(config) => config.warning.into_iter().collect(),
        Err(error) => vec![error.to_string()],
    };
    Ok(ConfigEditReport { path: path.display().to_string(), editor, warnings })
}
