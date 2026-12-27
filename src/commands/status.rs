//! `status`: how much is here, and how much is on the NAS. Read from manifests, without walking it.

use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, FixedOffset, Utc};
use schemars::JsonSchema;
use serde::Serialize;

use super::{
    Count, Freshness, Report, local_time,
    schedule::{self, Scheduler},
    session::Session,
};
use crate::domain::{
    manifest::Manifest,
    plan::Change,
    refs::{Dedup, LiveSet},
};

#[derive(Debug, Serialize, JsonSchema)]
pub struct SourceStatus {
    pub name: String,
    pub path: String,
    pub local: Count,
    /// New and changed files the next backup would look at.
    pub pending: Count,
    pub skipped: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct NasStatus {
    pub repository: String,
    pub host: String,
    pub latest_snapshot: Option<DateTime<FixedOffset>>,
    pub latest_bytes: u64,
    pub history_bytes: u64,
    pub deleted_bytes: u64,
    pub other_hosts_bytes: u64,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub oldest_snapshot: Option<DateTime<FixedOffset>>,
    pub oldest_snapshot_age_days: Option<i64>,
    pub dedup: Dedup,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StatusReport {
    pub sources: Vec<SourceStatus>,
    pub local_total: Count,
    pub nas: NasStatus,
    pub scheduler: Scheduler,
    pub freshness: Freshness,
    pub warnings: Vec<String>,
}

impl Report for StatusReport {
    const SCHEMA: &'static str = "chronocopy.status/1";

    fn warnings(&self) -> &[String] {
        &self.warnings
    }

    fn stale(&self) -> bool {
        self.freshness.stale
    }
}

pub fn run(session: &Session, now: DateTime<Utc>, max_age: Option<Duration>) -> Result<StatusReport> {
    let Session { repo, config, .. } = session;
    let previous = repo.latest(&config.host)?.map(|latest| latest.manifest);
    let (scan, plan) = session.compare(previous.as_ref(), false);
    let sources = config
        .sources
        .iter()
        .map(|source| SourceStatus {
            name: source.name.to_string(),
            path: source.path.display().to_string(),
            local: scan.files.iter().filter(|(k, _)| k.source == source.name).map(|(_, f)| f.size).collect(),
            pending: plan
                .transfers
                .iter()
                .filter(|t| t.key.source == source.name && t.change != Change::Verify)
                .map(|t| t.scanned.size)
                .collect(),
            skipped: scan.skipped.contains_key(&source.name),
        })
        .collect();

    let mine = repo.manifests(&config.host, config.jobs)?;
    let mut others = LiveSet::default();
    for host in repo.hosts()?.into_iter().filter(|host| host != &config.host) {
        repo.manifests(&host, config.jobs)?.iter().for_each(|m| others.add_manifest(m));
    }
    let mut latest = LiveSet::default();
    let mut deleted = LiveSet::default();
    if let Some(manifest) = mine.last() {
        latest.add(manifest, &manifest.files);
        latest.add_folders(manifest);
        deleted.add(manifest, manifest.deleted.iter().map(|t| &t.file));
    }
    let all = LiveSet::of(&mine);

    let other_hosts_bytes = others.size_without(&[&all]);
    let oldest = mine.first().map(|m: &Manifest| m.id.time());
    let nas = NasStatus {
        repository: repo.root().display().to_string(),
        host: config.host.to_string(),
        latest_snapshot: mine.last().map(|m| local_time(m.id.time())),
        latest_bytes: latest.size(),
        history_bytes: all.size_without(&[&latest, &deleted]),
        deleted_bytes: deleted.size_without(&[&latest]),
        other_hosts_bytes,
        total_bytes: all.size() + other_hosts_bytes,
        free_bytes: repo.free_space()?,
        oldest_snapshot: oldest.map(local_time),
        oldest_snapshot_age_days: oldest.map(|time| (now - time).num_days()),
        dedup: Dedup::of(&mine),
    };
    let freshness = Freshness::of(mine.last().map(|m| m.id.time()), now, max_age);
    let (scheduler, warning) = schedule::scheduler()?;
    let mut warnings = scan.warnings;
    warnings.extend(warning);
    warnings.extend(freshness.warning());
    Ok(StatusReport {
        local_total: Count { files: scan.files.len() as u64, bytes: scan.files.values().map(|f| f.size).sum() },
        sources,
        nas,
        scheduler,
        freshness,
        warnings,
    })
}
