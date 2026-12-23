//! `repo speedtest`: how fast the repository takes and gives back one large file and many small ones.

use std::{
    panic,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::Serialize;

use super::{progress::Event, report, session::Session};
use crate::{
    domain::{
        failure::{Code, Failure},
        size,
    },
    infra::repo::speedtest::{Noise, Scratch},
};

/// The small files add up to the size of the large one.
const SMALL_FILES: u64 = 1000;

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Size of the large file.
    pub size: u64,
    pub rounds: u32,
    pub break_lock: bool,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Speed {
    pub write_seconds: f64,
    pub write_bytes_per_second: u64,
    pub read_seconds: f64,
    pub read_bytes_per_second: u64,
}

impl Speed {
    fn of(bytes: u64, (write, read): (Duration, Duration)) -> Self {
        let per_second = |seconds: f64| (bytes as f64 / seconds.max(1e-9)) as u64;
        let (write_seconds, read_seconds) = (write.as_secs_f64(), read.as_secs_f64());
        Self {
            write_seconds,
            write_bytes_per_second: per_second(write_seconds),
            read_seconds,
            read_bytes_per_second: per_second(read_seconds),
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Measured {
    pub files: u64,
    /// Bytes in each file.
    pub file_size: u64,
    /// One for each round.
    pub runs: Vec<Speed>,
    /// All bytes of all rounds over all their time; the seconds are those of an average round.
    pub average: Speed,
}

impl Measured {
    fn new(files: u64, file_size: u64, times: &[(Duration, Duration)]) -> Self {
        let bytes = files * file_size;
        let rounds = times.len().max(1) as u32;
        let mean = |of: fn(&(Duration, Duration)) -> Duration| times.iter().map(of).sum::<Duration>() / rounds;
        let average = Speed::of(bytes, (mean(|time| time.0), mean(|time| time.1)));
        Self { files, file_size, runs: times.iter().map(|&time| Speed::of(bytes, time)).collect(), average }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SpeedtestReport {
    pub repository: String,
    /// How many small files were written and read at a time.
    pub jobs: u32,
    pub large: Measured,
    pub small: Measured,
    pub warnings: Vec<String>,
}

report!(SpeedtestReport => "chronocopy.speedtest/1");

pub fn run(session: &Session, options: Options) -> Result<SpeedtestReport> {
    let Session { repo, config, .. } = session;
    let Options { size, rounds, break_lock, now } = options;
    let file_size = size / SMALL_FILES;
    ensure!(
        file_size > 0,
        Failure::new(Code::Usage, "--size is too small", format!("Use at least {}.", size::format(SMALL_FILES)))
    );
    // Like a backup: no `cleanup` may empty `tmp/` meanwhile, and no backup may share the connection.
    let lock = repo.lock_for_backup(&config.host, break_lock)?;
    if let Ok(free) = repo.free_space() {
        let message = format!("{} are needed, but only {} are free", size::format(size), size::format(free));
        ensure!(
            free >= size,
            Failure::new(Code::Repository, message, "Free space on the NAS, or use a smaller --size.")
        );
    }

    let noise = Noise::new(now.timestamp_nanos_opt().unwrap_or_default().unsigned_abs());
    let jobs = config.jobs.get();
    let (mut large, mut small) = (Vec::new(), Vec::new());
    for _ in 0..rounds {
        let phases = ["Writing the large file…", "Reading the large file…"];
        large.push(measure(session, &noise, phases, 1, size, 1)?);
        let phases = ["Writing the small files…", "Reading the small files…"];
        small.push(measure(session, &noise, phases, SMALL_FILES, file_size, jobs)?);
    }

    Ok(SpeedtestReport {
        repository: repo.root().display().to_string(),
        jobs,
        large: Measured::new(1, size, &large),
        small: Measured::new(SMALL_FILES, file_size, &small),
        warnings: lock.recovered.clone(),
    })
}

/// Writes the files, reads them back and deletes them. Returns how long the first two took.
fn measure(
    session: &Session,
    noise: &Noise,
    phases: [&'static str; 2],
    files: u64,
    size: u64,
    jobs: u32,
) -> Result<(Duration, Duration)> {
    let Session { repo, interrupt, progress, .. } = session;
    let go_on = || interrupt.check();

    progress.emit(Event::Phase(phases[0]));
    let started = Instant::now();
    let written = several(jobs, files as usize, |_| repo.write_scratch(size, noise, &go_on))?;
    let write = started.elapsed();

    progress.emit(Event::Phase(phases[1]));
    let started = Instant::now();
    several(jobs, written.len(), |index| written[index].read(&go_on))?;
    let read = started.elapsed();

    progress.emit(Event::Phase("Deleting the test files…"));
    discard(written, jobs);
    Ok((write, read))
}

/// Runs `task` for every index below `count`, `jobs` at a time, and takes no new one after an error. The
/// results are in no particular order.
fn several<T: Send>(jobs: u32, count: usize, task: impl Fn(usize) -> Result<T> + Sync) -> Result<Vec<T>> {
    let (next, failed) = (AtomicUsize::new(0), AtomicBool::new(false));
    let work = || -> Result<Vec<T>> {
        let mut done = Vec::new();
        while !failed.load(Ordering::SeqCst) {
            let index = next.fetch_add(1, Ordering::SeqCst);
            if index >= count {
                break;
            }
            done.push(task(index).inspect_err(|_| failed.store(true, Ordering::SeqCst))?);
        }
        Ok(done)
    };
    thread::scope(|scope| {
        let workers: Vec<_> = (0..(jobs as usize).min(count)).map(|_| scope.spawn(work)).collect();
        let mut done = Vec::with_capacity(count);
        for worker in workers {
            done.extend(worker.join().unwrap_or_else(|payload| panic::resume_unwind(payload))?);
        }
        Ok(done)
    })
}

/// Deleting one file takes a round trip, so they too go `jobs` at a time.
fn discard(mut files: Vec<Scratch>, jobs: u32) {
    let share = files.len().div_ceil(jobs as usize).max(1);
    thread::scope(|scope| {
        while !files.is_empty() {
            let part = files.split_off(files.len().saturating_sub(share));
            scope.spawn(move || drop(part));
        }
    });
}
