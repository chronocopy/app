//! One module per command. They orchestrate; the rules live in `domain`, the file system in `infra`.

pub mod backup;
pub mod changes;
pub mod check;
pub mod cleanup;
pub mod compress;
pub mod config_check;
pub mod config_evaluate;
pub mod config_init;
pub mod config_open;
pub mod history;
pub mod init;
pub mod maintain;
pub mod maintenance;
pub mod progress;
pub mod ps;
pub mod purge;
pub mod restore;
pub mod schedule;
pub mod session;
pub mod speedtest;
pub mod status;

use std::{collections::BTreeMap, time::Duration};

use chrono::{DateTime, FixedOffset, Local, TimeDelta, Utc};
use schemars::JsonSchema;
use serde::Serialize;

use crate::domain::{
    duration,
    failure::Exit,
    pattern::parents,
    types::{FileKey, RelPath, Store},
};

/// The result of a command: printed as text or as one JSON document.
pub trait Report: Serialize + JsonSchema {
    /// The `schema` field of the JSON document.
    const SCHEMA: &'static str;

    fn schema(&self) -> &'static str {
        Self::SCHEMA
    }

    fn warnings(&self) -> &[String];

    /// Whether `--max-age` found the newest snapshot too old. Only `snapshots` and `status` can say so.
    fn stale(&self) -> bool {
        false
    }

    fn exit_code(&self) -> Exit {
        if self.stale() {
            Exit::Stale
        } else if self.warnings().is_empty() {
            Exit::Success
        } else {
            Exit::Warnings
        }
    }
}

/// `Report` for the reports whose schema and exit code need nothing special.
macro_rules! report {
    ($($report:ty => $schema:literal),*) => {
        $(impl $crate::commands::Report for $report {
            const SCHEMA: &'static str = $schema;

            fn warnings(&self) -> &[String] {
                &self.warnings
            }
        })*
    };
}
use report;

/// A folder and the files counted in it, in place of those files.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FolderTotal {
    /// Below the source; `null` is the source itself.
    pub path: Option<RelPath>,
    /// Only the files directly in the folder are counted: it is above the level, so its subfolders have
    /// entries of their own.
    pub direct_only: bool,
    #[serde(flatten)]
    pub total: Count,
}

/// The files of one source by folder, `level` deep: in path order, the source itself last, none at level 0.
/// Every file is counted once, so the entries add up to the source total.
pub fn by_folder<'a>(files: impl IntoIterator<Item = (&'a RelPath, u64)>, level: usize) -> Vec<FolderTotal> {
    if level == 0 {
        return Vec::new();
    }
    let mut counts = BTreeMap::<(Option<RelPath>, bool), Count>::new();
    for (path, size) in files {
        let direct_only = parents(path.as_str()).count() < level;
        counts.entry((path.folder(level), direct_only)).or_default().add(size);
    }
    let mut folders: Vec<_> =
        counts.into_iter().map(|((path, direct_only), total)| FolderTotal { path, direct_only, total }).collect();
    folders.sort_by_key(|folder| folder.path.is_none());
    folders
}

/// A backed-up file as reports show it.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FileInfo {
    #[serde(flatten)]
    pub key: FileKey,
    pub size: u64,
    pub modified: DateTime<FixedOffset>,
    pub hash: String,
    pub store: Store,
    /// Octal, such as `755`; absent for a symbolic link.
    pub permissions: Option<String>,
    /// Where a symbolic link points.
    pub link_target: Option<String>,
}

impl From<&crate::domain::manifest::FileEntry> for FileInfo {
    fn from(entry: &crate::domain::manifest::FileEntry) -> Self {
        Self {
            key: entry.key.clone(),
            size: entry.size,
            modified: local_time(DateTime::from_timestamp_nanos(entry.mtime)),
            hash: entry.hash.hex(),
            store: entry.store,
            permissions: entry.mode.map(|mode| mode.to_string()),
            link_target: entry.link.clone(),
        }
    }
}

/// Times are shown in local time, with the offset.
pub fn local_time(time: DateTime<Utc>) -> DateTime<FixedOffset> {
    time.with_timezone(&Local).fixed_offset()
}

#[derive(Debug, Clone, Copy, Default, Serialize, JsonSchema)]
pub struct Count {
    pub files: u64,
    pub bytes: u64,
}

impl Count {
    pub fn add(&mut self, bytes: u64) {
        self.files += 1;
        self.bytes += bytes;
    }
}

impl FromIterator<u64> for Count {
    fn from_iter<I: IntoIterator<Item = u64>>(sizes: I) -> Self {
        let mut count = Self::default();
        sizes.into_iter().for_each(|size| count.add(size));
        count
    }
}

/// How old the newest snapshot is. A backup that finds nothing to change writes no snapshot, so this is the
/// last time something was written, which can be later than the last successful run.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
pub struct Freshness {
    pub latest: Option<DateTime<FixedOffset>>,
    pub age_seconds: Option<i64>,
    /// The `--max-age` that was asked for.
    pub max_age_seconds: Option<u64>,
    /// `--max-age` was given and the newest snapshot is older, or there is none.
    pub stale: bool,
}

impl Freshness {
    pub fn of(latest: Option<DateTime<Utc>>, now: DateTime<Utc>, max_age: Option<Duration>) -> Self {
        let age = latest.map(|time| now - time);
        let stale =
            max_age.is_some_and(|max| age.is_none_or(|age| TimeDelta::from_std(max).is_ok_and(|max| age > max)));
        Self {
            latest: latest.map(local_time),
            age_seconds: age.map(|age| age.num_seconds()),
            max_age_seconds: max_age.map(|max| max.as_secs()),
            stale,
        }
    }

    /// What to tell a person who sees exit code 5.
    pub fn warning(&self) -> Option<String> {
        let max = self.max_age_seconds?;
        self.stale.then(|| match self.age_seconds {
            Some(age) => format!(
                "the newest snapshot is {} old, older than --max-age {}",
                duration::format(Duration::from_secs(age.max(0) as u64)),
                duration::exact(Duration::from_secs(max)),
            ),
            None => "there are no snapshots yet".into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freshness_is_stale_only_beyond_the_limit() {
        let now = Utc::now();
        let hour = Duration::from_secs(3600);
        let at = |seconds| Some(now - TimeDelta::seconds(seconds));
        assert!(!Freshness::of(at(60), now, Some(hour)).stale);
        assert!(!Freshness::of(at(3600), now, Some(hour)).stale, "exactly at the limit");
        assert!(Freshness::of(at(3601), now, Some(hour)).stale);
        assert!(Freshness::of(None, now, Some(hour)).stale, "no snapshot at all");
        assert!(!Freshness::of(at(999_999), now, None).stale, "no limit, no verdict");
        assert!(!Freshness::of(None, now, None).stale);
    }
}
