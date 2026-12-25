//! One task for each of many things, a few at a time, as the repository wants it: every call to the share is
//! a round trip.

use std::{
    panic,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    thread,
};

use anyhow::Result;

use crate::domain::types::Jobs;

/// Runs `task` for every index below `count`, `jobs` at a time, and takes no new one after an error. The
/// results are in index order, and of several errors the one with the lowest index is returned.
pub fn run<T: Send>(jobs: Jobs, count: usize, task: impl Fn(usize) -> Result<T> + Sync) -> Result<Vec<T>> {
    let (next, failed) = (AtomicUsize::new(0), AtomicBool::new(false));
    let work = || {
        let mut done = Vec::new();
        while !failed.load(Ordering::SeqCst) {
            let index = next.fetch_add(1, Ordering::SeqCst);
            if index >= count {
                break;
            }
            let result = task(index);
            if result.is_err() {
                failed.store(true, Ordering::SeqCst);
            }
            done.push((index, result));
        }
        done
    };
    let workers = (jobs.get() as usize).min(count);
    let mut done = if workers <= 1 {
        work()
    } else {
        thread::scope(|scope| {
            let spawned: Vec<_> = (0..workers).map(|_| scope.spawn(work)).collect();
            let joined =
                spawned.into_iter().map(|worker| worker.join().unwrap_or_else(|payload| panic::resume_unwind(payload)));
            joined.flatten().collect()
        })
    };
    // Indices are taken in order, so everything below a failed one has a result.
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
    use std::{thread, time::Duration};

    use anyhow::bail;

    use super::*;

    #[test]
    fn results_come_back_in_order_with_any_number_of_jobs() {
        for jobs in [1, 4, 16] {
            let jobs = Jobs::new(jobs).unwrap();
            // The first ones finish last.
            let slow_start = |index: usize| {
                thread::sleep(Duration::from_millis(20_u64.saturating_sub(index as u64)));
                Ok(index)
            };
            assert_eq!(run(jobs, 40, slow_start).unwrap(), (0..40).collect::<Vec<_>>());
            assert!(run(jobs, 0, slow_start).unwrap().is_empty());
        }
    }

    #[test]
    fn the_first_error_in_order_wins_and_ends_the_run() {
        let started = AtomicUsize::new(0);
        let failing = |index: usize| -> Result<()> {
            started.fetch_add(1, Ordering::SeqCst);
            // The later failure happens sooner.
            match index {
                2 => {
                    thread::sleep(Duration::from_millis(50));
                    bail!("two")
                }
                3 => bail!("three"),
                _ => Ok(()),
            }
        };
        let error = run(Jobs::new(4).unwrap(), 1000, failing).unwrap_err();
        assert_eq!(error.to_string(), "two");
        assert!(started.load(Ordering::SeqCst) < 1000);
    }
}
