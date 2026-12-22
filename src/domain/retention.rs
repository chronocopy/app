//! How long history is kept: every date within the last N days must stay restorable.
//! How fine it is: older days may be reduced to their last snapshot.

use chrono::{DateTime, Days, NaiveDate, TimeDelta, TimeZone, Utc};

use super::{manifest::Tombstone, types::SnapshotId};

fn cutoff(now: DateTime<Utc>, days: u32) -> DateTime<Utc> {
    now.checked_sub_signed(TimeDelta::days(days.into())).unwrap_or(DateTime::<Utc>::MIN_UTC)
}

/// The snapshots to delete. `ids` must be sorted oldest first.
///
/// The newest snapshot older than the window stays, because it describes the window's first days.
/// That also means the newest snapshot of all is never deleted.
pub fn expired(ids: &[SnapshotId], now: DateTime<Utc>, days: u32) -> Vec<SnapshotId> {
    let cutoff = cutoff(now, days);
    let older = ids.iter().take_while(|id| id.time() <= cutoff).count();
    ids[..older.saturating_sub(1)].to_vec()
}

/// The snapshots that a daily history can do without: each one that is followed by another of the same
/// day in `zone`, before today and the `days` days before it. `ids` must be sorted oldest first.
///
/// The newest snapshot of all is followed by none, so it is never among them.
pub fn daily_surplus<Tz: TimeZone>(ids: &[SnapshotId], now: DateTime<Utc>, days: u32, zone: &Tz) -> Vec<SnapshotId> {
    let day = |time: DateTime<Utc>| time.with_timezone(zone).date_naive();
    let first_full = day(now).checked_sub_days(Days::new(days.into())).unwrap_or(NaiveDate::MIN);
    ids.windows(2)
        .filter(|pair| day(pair[0].time()) == day(pair[1].time()) && day(pair[0].time()) < first_full)
        .map(|pair| pair[0])
        .collect()
}

pub fn tombstone_expired(tombstone: &Tombstone, now: DateTime<Utc>, days: u32) -> bool {
    tombstone.deleted_at < cutoff(now, days)
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;

    use super::*;

    fn id(day: u32) -> SnapshotId {
        SnapshotId::parse(&format!("2026-12-{day:02}T12-00-00Z")).unwrap()
    }

    fn removed(days_of_december: &[u32], keep: u32) -> Vec<SnapshotId> {
        let ids: Vec<_> = days_of_december.iter().map(|&day| id(day)).collect();
        expired(&ids, id(30).time(), keep)
    }

    /// The zone is an hour ahead, so 23:30 UTC already belongs to the next day.
    #[test]
    fn a_day_keeps_its_last_snapshot() {
        let ids = ["20T08-00", "20T22-30", "20T23-30", "21T10-00", "28T10-00", "28T11-00"]
            .map(|time| SnapshotId::parse(&format!("2026-12-{time}-00Z")).unwrap());
        let zone = FixedOffset::east_opt(3600).unwrap();
        let surplus = |days| daily_surplus(&ids, id(28).time(), days, &zone);
        assert_eq!(surplus(0), [ids[0], ids[2]], "today and the newest stay");
        assert_eq!(surplus(7), [ids[0]]);
        assert_eq!(surplus(8), []);
        assert_eq!(surplus(u32::MAX), []);
    }

    #[test]
    fn keeps_the_window_and_the_snapshot_that_opens_it() {
        assert_eq!(removed(&[1, 2, 3, 25, 28], 10), [id(1), id(2)]);
        assert_eq!(removed(&[1, 25], 10), []);
        assert_eq!(removed(&[1, 2], 10), [id(1)]);
        assert_eq!(removed(&[25, 28], 10), []);
        assert_eq!(removed(&[], 10), []);
        assert_eq!(removed(&[1, 2], u32::MAX), []);
        assert_eq!(removed(&[1, 2], 0), [id(1)]);
    }
}
