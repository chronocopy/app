//! `config init`: write a starter config file for the user to edit.

use std::path::Path;

use anyhow::{Context, Result};
use schemars::JsonSchema;
use serde::Serialize;

use super::report;
use crate::infra::config;

#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigInitReport {
    /// The file that was written.
    pub path: String,
    pub warnings: Vec<String>,
}

report!(ConfigInitReport => "chronocopy.config-init/1");

pub fn run(path: &Path) -> Result<ConfigInitReport> {
    let path = std::path::absolute(path).context("invalid config path")?;
    config::write_starter(&path)?;
    Ok(ConfigInitReport { path: path.display().to_string(), warnings: vec![] })
}
