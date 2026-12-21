//! One module per command. They orchestrate; the rules live in `domain`, the file system in `infra`.

pub mod backup;
pub mod check;
pub mod cleanup;
pub mod config_check;
pub mod config_evaluate;
pub mod config_init;
pub mod config_open;
pub mod history;
pub mod init;
pub mod maintenance;
pub mod progress;
pub mod ps;
pub mod purge;
pub mod restore;
pub mod schedule;
pub mod session;
pub mod status;

use chrono::{DateTime, FixedOffset, Local, Utc};
use schemars::JsonSchema;
use serde::Serialize;

use crate::domain::types::{FileKey, Store};

/// The result of a command: printed as text or as one JSON document.
pub trait Report: Serialize + JsonSchema {
    /// The `schema` field of the JSON document.
    const SCHEMA: &'static str;

    fn schema(&self) -> &'static str {
        Self::SCHEMA
    }

    fn warnings(&self) -> &[String];

    fn exit_code(&self) -> u8 {
        if self.warnings().is_empty() { 0 } else { 2 }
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

/// A backed-up file as reports show it.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FileInfo {
    #[serde(flatten)]
    pub key: FileKey,
    pub size: u64,
    pub modified: DateTime<FixedOffset>,
    pub hash: String,
    pub store: Store,
    /// Octal, such as `755`.
    pub permissions: Option<String>,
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
