//! `repo init`: create the repository layout.

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::Serialize;

use super::{report, session::Link};
use crate::infra::repo::Repo;

#[derive(Debug, Serialize, JsonSchema)]
pub struct InitReport {
    pub repository: String,
    pub warnings: Vec<String>,
}

report!(InitReport => "chronocopy.init/1");

pub fn run(link: &Link, now: DateTime<Utc>) -> anyhow::Result<InitReport> {
    let repo = Repo::init(&link.root, now)?;
    Ok(InitReport { repository: repo.root().display().to_string(), warnings: vec![] })
}
