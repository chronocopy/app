//! What `backup --maintain` does after the backup: `compress` and `cleanup`, when they are due. It deletes
//! nothing itself, and it never breaks a lock.

use anyhow::Result;
use chrono::{DateTime, Local, Utc};

use super::{
    cleanup::{self, CleanupReport},
    compress::{self, CompressReport},
    schedule,
    session::Session,
};
use crate::{
    domain::{
        failure::{Code, Failure},
        schedule::{Hour, Upkeep, runs},
    },
    infra::{config::Config, launchd},
};

#[derive(Debug)]
pub enum Outcome {
    Compressed(CompressReport),
    CleanedUp(CleanupReport),
    /// Another run holds the repository; the warning says so.
    Deferred(String),
}

/// The upkeep the config has a retention value for, in the order it runs.
pub fn configured(config: &Config) -> Vec<Upkeep> {
    let set = |upkeep: &Upkeep| match upkeep {
        Upkeep::Compress => config.compress_after_days.is_some(),
        Upkeep::Cleanup => config.keep_days.is_some(),
    };
    Upkeep::ALL.into_iter().filter(set).collect()
}

/// The configured upkeep that is due: its hour has come and the log of the scheduled runs has not seen it
/// lately.
pub fn due(config: &Config, from: Hour, now: DateTime<Utc>) -> Result<Vec<Upkeep>> {
    let runs = runs(&launchd::read_log(&schedule::log_file()?)?.unwrap_or_default());
    let now = now.with_timezone(&Local).naive_local();
    Ok(configured(config).into_iter().filter(|upkeep| upkeep.due(&runs, now, from)).collect())
}

pub fn run(session: &Session, upkeep: Upkeep, now: DateTime<Utc>) -> Result<Outcome> {
    let (dry_run, break_lock) = (false, false);
    let outcome = match upkeep {
        Upkeep::Compress => {
            let options = compress::Options { after_days: None, dry_run, break_lock, now };
            compress::run(session, options).map(Outcome::Compressed)
        }
        Upkeep::Cleanup => {
            let options = cleanup::Options { keep_days: None, dry_run, break_lock, sweep: false, now };
            cleanup::run(session, options).map(Outcome::CleanedUp)
        }
    };
    outcome.or_else(|error| match error.downcast_ref::<Failure>() {
        Some(failure) if failure.code == Code::Locked => {
            Ok(Outcome::Deferred(format!("{} is put off to the next run: {}", upkeep.name(), failure.message)))
        }
        _ => Err(error),
    })
}
