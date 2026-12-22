//! `schedule log --follow`: print what is appended to the log until interrupted.

use std::{
    io::{self, Write},
    thread,
    time::Duration,
};

use anyhow::Result;

use super::render::safe;
use crate::{domain::schedule::stamp, infra::launchd::LogTail};

const POLL: Duration = Duration::from_millis(500);

/// Runs until Ctrl-C ends the process, or stdout is closed, as in `| head`.
pub fn run(mut tail: LogTail) -> Result<()> {
    let mut stdout = io::stdout();
    loop {
        thread::sleep(POLL);
        let shown = shown(&tail.appended()?);
        if !shown.is_empty() && stdout.write_all(shown.as_bytes()).and_then(|()| stdout.flush()).is_err() {
            return Ok(());
        }
    }
}

/// Appended log text as it is printed: an empty line before each run, as in `schedule log`. The log holds
/// file names, so control characters are shown as `?`, but line breaks stay.
fn shown(text: &str) -> String {
    text.split_inclusive('\n')
        .map(|part| {
            let (line, end) = part.strip_suffix('\n').map_or((part, ""), |line| (line, "\n"));
            let gap = if stamp(line).is_some() { "\n" } else { "" };
            format!("{gap}{}{end}", safe(line))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_line_comes_before_each_run() {
        assert_eq!(
            shown("done\n--- 2026-12-21 09:00:00\n--- not a time\nbad\x1b\nhalf"),
            "done\n\n--- 2026-12-21 09:00:00\n--- not a time\nbad?\nhalf"
        );
    }
}
