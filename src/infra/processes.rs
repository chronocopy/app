//! The other chronocopy processes of this machine, as `/bin/ps` sees them.

use std::{process::Command, time::Duration};

use anyhow::{Context, Result, ensure};

#[derive(Debug, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    /// How long it has been running.
    pub age: Duration,
    /// The program and its arguments.
    pub command: String,
}

/// Every chronocopy process but this one.
pub fn others() -> Result<Vec<Process>> {
    let output = Command::new("/bin/ps")
        .args(["-A", "-ww", "-o", "pid=,etime=,ucomm=,args="])
        .output()
        .context("cannot run /bin/ps")?;
    ensure!(output.status.success(), "/bin/ps failed: {}", String::from_utf8_lossy(&output.stderr).trim());
    Ok(parse(&String::from_utf8_lossy(&output.stdout), std::process::id()))
}

fn parse(listing: &str, own: u32) -> Vec<Process> {
    listing.lines().filter_map(process).filter(|process| process.pid != own).collect()
}

fn process(line: &str) -> Option<Process> {
    let (pid, rest) = line.trim_start().split_once(' ')?;
    let (age, rest) = rest.trim_start().split_once(' ')?;
    let command = rest.trim_start().strip_prefix(env!("CARGO_PKG_NAME"))?.strip_prefix(' ')?.trim();
    Some(Process { pid: pid.parse().ok()?, age: elapsed(age)?, command: command.into() })
}

/// `[[dd-]hh:]mm:ss`. The `ps` of some Linux versions wraps around for a process that has only just
/// started and reports millions of days, which counts as no time at all. The process itself must stay
/// listed, or its lock would look left behind.
fn elapsed(text: &str) -> Option<Duration> {
    let (days, clock) = text.split_once('-').unwrap_or(("0", text));
    let seconds = clock.split(':').try_fold(0, |total, part| part.parse::<u64>().ok().map(|n| total * 60 + n))?;
    let days = days.parse::<u64>().ok()?;
    Some(if days > 36_500 { Duration::ZERO } else { Duration::from_secs(days * 86_400 + seconds) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_other_chronocopy_processes_only() {
        let listing = "    1 04-23:34:56 launchd          /sbin/launchd\n  \
                       42       00:07 chronocopy       /usr/local/bin/chronocopy backup --timestamp\n  \
                       43    01:02:03 chronocopy       chronocopy check\n  \
                       44  2-00:00:01 chronocopy       chronocopy ps\n  \
                       45       00:01 chronocopy-help  chronocopy-help\n  \
                       46       00:01 vim              vim chronocopy notes.txt\n";
        let found = parse(listing, 44);
        let ages: Vec<_> = found.iter().map(|p| (p.pid, p.age.as_secs())).collect();
        assert_eq!(ages, [(42, 7), (43, 3723)]);
        assert_eq!(found[0].command, "/usr/local/bin/chronocopy backup --timestamp");
        assert_eq!(elapsed("2-00:00:01"), Some(Duration::from_secs(172_801)));
    }

    #[test]
    fn a_wrapped_elapsed_time_counts_as_just_started() {
        let found = parse(" 42 441077234-00:18:40 chronocopy chronocopy check\n", 1);
        assert_eq!(found[0].age, Duration::ZERO);
    }
}
