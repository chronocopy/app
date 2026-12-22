//! `config check`: show what the config resolves to, and optionally try the connection.

use std::collections::BTreeMap;

use anyhow::Result;
use schemars::JsonSchema;
use serde::Serialize;

use super::{report, session::Link};
use crate::infra::{
    config::{Config, Location},
    interrupt::Interrupt,
    mount::Notify,
    repo::Repo,
};

#[derive(Debug, Serialize, JsonSchema)]
pub struct SourceSummary {
    pub name: String,
    pub path: String,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    /// Whether `.gitignore` files inside the folder are obeyed.
    pub gitignore: bool,
    pub gitignore_keep: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigReport {
    /// A path, or the SMB address without the password.
    pub repository: String,
    pub host: String,
    /// How many files `backup` copies at the same time.
    pub jobs: u32,
    pub sources: Vec<SourceSummary>,
    pub default_limit: u64,
    pub limits_by_extension: BTreeMap<String, u64>,
    pub keep_days: Option<u32>,
    pub compress_after_days: Option<u32>,
    /// Whether `--connect` mounted the share and found a writable repository.
    pub connected: bool,
    pub warnings: Vec<String>,
}

report!(ConfigReport => "chronocopy.config-check/1");

pub fn run(
    config: &Config,
    connect: bool,
    no_mount: bool,
    interrupt: &Interrupt,
    notify: Notify,
) -> Result<ConfigReport> {
    let repository = match &config.location {
        Location::Path(path) => path.display().to_string(),
        Location::Smb(smb) => {
            let path = smb.path.as_ref().map(|path| format!("/{path}")).unwrap_or_default();
            format!("{}{path} (password ********)", smb.address)
        }
    };
    let mut warnings = Vec::new();
    if connect {
        let link = Link::open(config, no_mount, interrupt, notify)?;
        let checked = Repo::open(&link.root).and_then(|repo| repo.check_writable());
        warnings.extend(link.close(notify));
        checked?;
    }
    Ok(ConfigReport {
        repository,
        host: config.host.to_string(),
        jobs: config.jobs.get(),
        sources: config
            .sources
            .iter()
            .map(|source| SourceSummary {
                name: source.name.to_string(),
                path: source.path.display().to_string(),
                include: source.include.clone(),
                exclude: source.exclude.clone(),
                gitignore: source.gitignore.is_some(),
                gitignore_keep: source.gitignore.clone().unwrap_or_default(),
            })
            .collect(),
        default_limit: config.large.default_limit,
        limits_by_extension: config.large.by_extension.clone(),
        keep_days: config.keep_days,
        compress_after_days: config.compress_after_days,
        connected: connect,
        warnings,
    })
}
