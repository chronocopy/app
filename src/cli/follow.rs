//! `schedule log --follow`: print what is appended to the log until interrupted.

use std::{
    io::{self, Write},
    thread,
    time::Duration,
};

use anyhow::Result;

use super::render::safe;
use crate::infra::launchd::LogTail;

const POLL: Duration = Duration::from_millis(500);

/// Runs until Ctrl-C ends the process, or stdout is closed, as in `| head`.
pub fn run(mut tail: LogTail) -> Result<()> {
    let mut stdout = io::stdout();
    loop {
        thread::sleep(POLL);
        let text = tail.appended()?;
        // The log holds file names, so control characters are shown as `?`, but line breaks stay.
        let shown: String = text
            .split_inclusive('\n')
            .map(|line| match line.strip_suffix('\n') {
                Some(line) => format!("{}\n", safe(line)),
                None => safe(line).into_owned(),
            })
            .collect();
        if !shown.is_empty() && stdout.write_all(shown.as_bytes()).and_then(|()| stdout.flush()).is_err() {
            return Ok(());
        }
    }
}
