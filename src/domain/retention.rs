//! How long history is kept: every date within the last N days must stay restorable.

use chrono::{DateTime, TimeDelta, Utc};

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

pub fn tombstone_expired(tombstone: &Tombstone, now: DateTime<Utc>, days: u32) -> bool {
    tombstone.deleted_at < cutoff(now, days)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(day: u32) -> SnapshotId {
        SnapshotId::parse(&format!("2026-12-{day:02}T12-00-00Z")).unwrap()
    }

    fn removed(days_of_december: &[u32], keep: u32) -> Vec<SnapshotId> {
        let ids: Vec<_> = days_of_december.iter().map(|&day| id(day)).collect();
        expired(&ids, id(30).time(), keep)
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
