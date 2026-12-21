//! Turning what the user types (`2026-12-20`, `~1`, `latest`) into a snapshot.

use std::str::FromStr;

use anyhow::{Result, bail};
use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeDelta, TimeZone, Utc};

use super::{
    failure::{Code, Failure},
    types::SnapshotId,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DateSpec {
    /// `~N`, counting back from the newest snapshot.
    Back(usize),
    Exact(SnapshotId),
    /// A span of local time: a day, a minute or a second. `end` is exclusive.
    During {
        start: NaiveDateTime,
        end: NaiveDateTime,
    },
}

impl FromStr for DateSpec {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        if text == "latest" {
            return Ok(Self::Back(0));
        }
        if let Some(back) = text.strip_prefix('~').and_then(|n| n.parse().ok()) {
            return Ok(Self::Back(back));
        }
        if let Ok(id) = SnapshotId::parse(text) {
            return Ok(Self::Exact(id));
        }
        // Each form covers its whole unit, so a time copied from `versions` includes that minute.
        if let Ok(day) = NaiveDate::parse_from_str(text, "%Y-%m-%d")
            && let Some(next) = day.succ_opt()
        {
            let midnight = |day: NaiveDate| day.and_time(Default::default());
            return Ok(Self::During { start: midnight(day), end: midnight(next) });
        }
        for (format, unit) in [("%Y-%m-%dT%H:%M:%S", 1), ("%Y-%m-%dT%H:%M", 60)] {
            if let Ok(time) = NaiveDateTime::parse_from_str(text, format) {
                return Ok(Self::During { start: time, end: time + TimeDelta::seconds(unit) });
            }
        }
        bail!("invalid date {text:?}: use 2026-12-20, 2026-12-20T15:05, a snapshot id, latest or ~N")
    }
}

impl DateSpec {
    /// Picks from `ids`, which must be sorted oldest first.
    pub fn resolve<Tz: TimeZone>(&self, ids: &[SnapshotId], zone: &Tz) -> Result<SnapshotId> {
        let Some(&oldest) = ids.first() else {
            bail!(Failure::new(Code::NotFound, "there are no snapshots yet", "Run `chronocopy backup` first."))
        };
        let found = match self {
            Self::Back(back) => ids.iter().rev().nth(*back).copied(),
            Self::Exact(id) => ids.contains(id).then_some(*id),
            Self::During { end, .. } => {
                let end = to_utc(*end, zone);
                ids.iter().rev().find(|id| id.time() < end).copied()
            }
        };
        found.ok_or_else(|| {
            let hint = format!("The oldest snapshot is {oldest}; `chronocopy snapshots` shows all of them.");
            Failure::new(Code::NotFound, "no snapshot matches that date", hint).into()
        })
    }
}

impl DateSpec {
    /// The instant the date starts, for ranges such as `versions --since`.
    pub fn start<Tz: TimeZone>(&self, ids: &[SnapshotId], zone: &Tz) -> Result<DateTime<Utc>> {
        match self {
            Self::During { start, .. } => Ok(to_utc(*start, zone)),
            exact => exact.resolve(ids, zone).map(|id| id.time()),
        }
    }
}

/// A local time that occurs twice takes the later instant; one skipped by DST moves an hour on.
pub fn to_utc<Tz: TimeZone>(local: NaiveDateTime, zone: &Tz) -> DateTime<Utc> {
    zone.from_local_datetime(&local)
        .latest()
        .or_else(|| zone.from_local_datetime(&(local + TimeDelta::hours(1))).latest())
        .map_or_else(|| local.and_utc(), |time| time.with_timezone(&Utc))
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;

    use super::*;

    fn ids() -> Vec<SnapshotId> {
        ["2026-12-01T17-00-00Z", "2026-12-05T08-30-42Z", "2026-12-20T13-30-00Z"]
            .map(|s| SnapshotId::parse(s).unwrap())
            .to_vec()
    }

    fn pick(text: &str) -> Result<String> {
        let zone = FixedOffset::east_opt(3600).unwrap();
        Ok(text.parse::<DateSpec>()?.resolve(&ids(), &zone)?.to_string())
    }

    #[test]
    fn every_form() {
        assert_eq!(pick("2026-12-05").unwrap(), "2026-12-05T08-30-42Z");
        assert_eq!(pick("2026-12-05T09:30").unwrap(), "2026-12-05T08-30-42Z");
        assert_eq!(pick("2026-12-05T09:30:41").unwrap(), "2026-12-01T17-00-00Z");
        assert_eq!(pick("2026-12-01T17-00-00Z").unwrap(), "2026-12-01T17-00-00Z");
        assert_eq!(pick("latest").unwrap(), "2026-12-20T13-30-00Z");
        assert_eq!(pick("~2").unwrap(), "2026-12-01T17-00-00Z");
    }

    #[test]
    fn too_old_names_the_oldest() {
        let error = pick("2026-11-01").unwrap_err().to_string();
        assert!(error.contains("2026-12-01T17-00-00Z"), "{error}");
        assert!(pick("~3").is_err());
        assert!(pick("yesterday").is_err());
        assert!(pick("2026-12-01T17-00-01Z").is_err());
    }
}
