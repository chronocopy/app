//! Progress, unless `--no-progress`: one line on stderr per finished file and, on a terminal, a live line below it.

use std::{
    collections::BTreeMap,
    io::{self, IsTerminal, Write},
    time::{Duration, Instant},
};

use super::render::{number, safe};
use crate::{
    commands::progress::{Event, Outcome, Progress, Stage},
    domain::size,
    infra::sys,
};

const REDRAW: Duration = Duration::from_millis(100);
const CLEAR_LINE: &str = "\r\x1b[K";

pub fn on_stderr() -> Progress {
    let live = io::stderr().is_terminal();
    let mut view = View::default();
    let (mut started, mut drawn) = (Instant::now(), None::<Instant>);
    Progress::new(move |event| {
        if matches!(event, Event::Start { .. }) {
            started = Instant::now();
        }
        let finished = view.apply(event);
        // Progress is a courtesy: a closed stderr must not stop a backup.
        let mut out = io::stderr().lock();
        if !live {
            finished.iter().for_each(|line| drop(writeln!(out, "{line}")));
            return;
        }
        let ending = matches!(event, Event::End);
        if !ending && finished.is_none() && drawn.is_some_and(|at| at.elapsed() < REDRAW) {
            return;
        }
        let _ = write!(out, "{CLEAR_LINE}");
        finished.iter().for_each(|line| drop(writeln!(out, "{line}")));
        let width = sys::terminal_width().unwrap_or(80);
        if let Some(status) = view.status(started.elapsed(), width).filter(|_| !ending) {
            let _ = write!(out, "{status}");
            drawn = Some(Instant::now());
        }
    })
}

/// The same finished lines and live status as on stderr, handed to a caller that draws them itself.
pub(super) fn relayed(mut send: impl FnMut(Option<String>, Option<String>) + 'static) -> Progress {
    let mut view = View::default();
    let (mut started, mut drawn) = (Instant::now(), None::<Instant>);
    Progress::new(move |event| {
        if matches!(event, Event::Start { .. }) {
            started = Instant::now();
        }
        let finished = view.apply(event);
        if finished.is_none() && drawn.is_some_and(|at| at.elapsed() < REDRAW) {
            return;
        }
        let width = sys::terminal_width().unwrap_or(80).saturating_sub(4);
        let status = view.status(started.elapsed(), width);
        if status.is_some() {
            drawn = Some(Instant::now());
        }
        send(finished, status);
    })
}

struct Current {
    name: String,
    size: u64,
    stage: Option<Stage>,
    /// Bytes of this stage so far.
    count: u64,
}

/// What is known about the run, and how it reads.
#[derive(Default)]
struct View {
    started: bool,
    files: u64,
    bytes: u64,
    files_done: u64,
    bytes_done: u64,
    /// Bytes actually copied or checked, for the speed.
    moved: u64,
    /// The files being worked on, by id. The first one has been running the longest.
    running: BTreeMap<usize, Current>,
}

impl View {
    /// Takes in an event and returns the line that stays on screen, if it produced one.
    fn apply(&mut self, event: Event) -> Option<String> {
        match event {
            Event::Phase(text) => return Some(text.into()),
            Event::Start { files, bytes } => *self = Self { started: true, files, bytes, ..Self::default() },
            Event::File { id, name, size } => {
                // A file name must not be able to move the cursor or break the line.
                let name = safe(name).into_owned();
                self.running.insert(id, Current { name, size, stage: None, count: 0 });
            }
            Event::Bytes(id, stage, count) => {
                if let Some(current) = self.running.get_mut(&id) {
                    if current.stage != Some(stage) {
                        (current.stage, current.count) = (Some(stage), 0);
                    }
                    current.count += count;
                    if stage != Stage::Reading {
                        self.moved += count;
                    }
                }
            }
            Event::FileDone(id, outcome) => {
                let current = self.running.remove(&id)?;
                self.files_done += 1;
                self.bytes_done += current.size;
                let size = size::format(current.size);
                return Some(format!("[{:>3}%] {size:>9}  {}{}", self.percent(), current.name, note(outcome)));
            }
            Event::End => {}
        }
        None
    }

    /// Bytes of the finished files and of the running ones. A retried copy cannot exceed its file.
    fn bytes_so_far(&self) -> u64 {
        let running = self.running.values().filter(|current| current.stage != Some(Stage::Reading));
        self.bytes_done + running.map(|current| current.count.min(current.size)).sum::<u64>()
    }

    fn percent(&self) -> u64 {
        let (done, total) =
            if self.bytes > 0 { (self.bytes_so_far(), self.bytes) } else { (self.files_done, self.files) };
        (done.min(total) * 100).checked_div(total).unwrap_or(100)
    }

    fn status(&self, elapsed: Duration, width: usize) -> Option<String> {
        if !self.started {
            return None;
        }
        let mut line = format!(" {:>3}%  {}/{} files", self.percent(), number(self.files_done), number(self.files));
        if self.bytes > 0 {
            line += &format!("  {}/{}", size::format(self.bytes_so_far()), size::format(self.bytes));
            if elapsed >= Duration::from_secs(1) {
                let speed = (self.moved as f64 / elapsed.as_secs_f64()) as u64;
                line += &format!("  {}/s", size::format(speed));
            }
        }
        if let Some((_, current)) = self.running.first_key_value() {
            let stage = current.stage.filter(|_| current.size > 0).map(|stage| {
                let label = match stage {
                    Stage::Reading => "reading",
                    Stage::Copying => "copying",
                    Stage::Checking => "checking",
                };
                format!("  {label} {}%", current.count.min(current.size) * 100 / current.size)
            });
            let mut stage = stage.unwrap_or_default();
            if self.running.len() > 1 {
                stage += &format!("  +{} more", self.running.len() - 1);
            }
            let room = width.saturating_sub(line.chars().count() + stage.len() + 3);
            line += &format!("  {}{stage}", shorten(&current.name, room));
        }
        // One column short of the width, so the terminal never wraps the live line.
        Some(line.chars().take(width.saturating_sub(1)).collect())
    }
}

fn note(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Done => "",
        Outcome::AlreadyStored => "  (already stored)",
        Outcome::Skipped => "  (skipped)",
        Outcome::Missing => "  (MISSING)",
        Outcome::Damaged => "  (DAMAGED)",
        Outcome::Newer => "  (newer than the snapshot)",
    }
}

/// Keeps the end of a long path, which says which file it is.
fn shorten(name: &str, room: usize) -> String {
    let length = name.chars().count();
    if length <= room {
        return name.into();
    }
    match room.checked_sub(1) {
        Some(keep) => std::iter::once('…').chain(name.chars().skip(length - keep)).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(files: u64, bytes: u64) -> View {
        let mut view = View::default();
        view.apply(Event::Start { files, bytes });
        view
    }

    #[test]
    fn percentage_goes_by_bytes_and_reading_does_not_count() {
        let mut view = view(2, 4000);
        view.apply(Event::File { id: 0, name: "docs/a", size: 3000 });
        view.apply(Event::Bytes(0, Stage::Reading, 3000));
        assert_eq!(view.percent(), 0);
        view.apply(Event::Bytes(0, Stage::Copying, 1000));
        assert_eq!(view.percent(), 25);
        let status = view.status(Duration::from_secs(2), 100).unwrap();
        assert_eq!(status, "  25%  0/2 files  1.0 KB/4.0 KB  500 B/s  docs/a  copying 33%");
        let line = view.apply(Event::FileDone(0, Outcome::Done)).unwrap();
        assert_eq!(line, "[ 75%]    3.0 KB  docs/a");
        view.apply(Event::File { id: 0, name: "docs/b", size: 1000 });
        let line = view.apply(Event::FileDone(0, Outcome::AlreadyStored)).unwrap();
        assert_eq!(line, "[100%]    1.0 KB  docs/b  (already stored)");
    }

    #[test]
    fn files_copied_at_once_add_up_and_the_oldest_is_shown() {
        let mut view = view(3, 6000);
        view.apply(Event::File { id: 0, name: "docs/a", size: 1000 });
        view.apply(Event::File { id: 1, name: "docs/b", size: 2000 });
        view.apply(Event::File { id: 2, name: "docs/c", size: 3000 });
        view.apply(Event::Bytes(1, Stage::Copying, 2000));
        view.apply(Event::Bytes(0, Stage::Copying, 500));
        view.apply(Event::Bytes(2, Stage::Reading, 3000));
        assert_eq!(view.percent(), 41);
        let status = view.status(Duration::from_secs(1), 100).unwrap();
        assert_eq!(status, "  41%  0/3 files  2.5 KB/6.0 KB  2.5 KB/s  docs/a  copying 50%  +2 more");
        let line = view.apply(Event::FileDone(1, Outcome::Done)).unwrap();
        assert_eq!(line, "[ 41%]    2.0 KB  docs/b");
        view.apply(Event::FileDone(0, Outcome::Done));
        let status = view.status(Duration::from_secs(1), 100).unwrap();
        assert!(status.ends_with("docs/c  reading 100%"), "{status}");
    }

    #[test]
    fn a_retried_copy_never_passes_the_total() {
        let mut view = view(1, 100);
        view.apply(Event::File { id: 0, name: "a", size: 100 });
        view.apply(Event::Bytes(0, Stage::Copying, 80));
        view.apply(Event::Bytes(0, Stage::Copying, 100));
        assert_eq!(view.percent(), 100);
    }

    #[test]
    fn without_bytes_it_goes_by_files() {
        let mut empty = view(0, 0);
        assert_eq!(empty.percent(), 100);
        assert!(empty.apply(Event::FileDone(0, Outcome::Done)).is_none());

        let mut quick = view(4, 0);
        quick.apply(Event::File { id: 0, name: "a", size: 10 });
        quick.apply(Event::FileDone(0, Outcome::Missing));
        assert_eq!(quick.percent(), 25);
        assert_eq!(quick.status(Duration::from_secs(5), 80).unwrap(), "  25%  1/4 files");
    }

    #[test]
    fn long_and_hostile_names_stay_on_one_line() {
        assert_eq!(shorten("photos/2026/IMG_0412.jpg", 13), "…IMG_0412.jpg");
        assert_eq!(shorten("short", 13), "short");
        assert_eq!(shorten("anything", 0), "");

        let mut view = view(1, 10);
        view.apply(Event::File { id: 0, name: "a\n\x1b[2Jb/very/long/path/that/goes/on/and/on/file.txt", size: 10 });
        let status = view.status(Duration::ZERO, 50).unwrap();
        assert!(status.chars().count() < 50 && status.ends_with("file.txt"), "{status:?}");
        assert!(!status.contains(['\n', '\x1b']));
    }
}
