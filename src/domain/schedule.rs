//! The scheduled backup: how often it runs, the launchd agent that says so, and the upkeep it can do.

use std::str::FromStr;

use chrono::{NaiveDateTime, Timelike};
use schemars::JsonSchema;
use serde::Serialize;

/// The name launchd knows the agent by.
pub const LABEL: &str = "com.chronocopy.backup";

/// The argument of the agent's `backup` that turns [`Upkeep`] on.
pub const MAINTAIN: &str = "--maintain";

/// The hour from which the agent file says that the scheduled runs also do [`Upkeep`]; `None` if they do not.
pub fn maintenance_hour(plist: &str) -> Option<Hour> {
    let flag = string(MAINTAIN);
    let after = &plist[plist.find(&flag)? + flag.len()..];
    let start = after.find("<string>")? + "<string>".len();
    after[start..start + after[start..].find("</string>")?].parse().ok()
}

/// A full hour of the day in local time, before which there is no [`Upkeep`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Hour(u8);

impl Hour {
    /// What `--maintain` without a number means.
    pub const DEFAULT: &str = "9";

    pub fn get(self) -> u8 {
        self.0
    }
}

impl FromStr for Hour {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.parse().ok().filter(|hour| *hour < 24).map(Self).ok_or_else(|| "expected an hour from 0 to 23".into())
    }
}

/// What `backup --maintain` does after the backup, to keep the history in bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Upkeep {
    Compress,
    Cleanup,
}

impl Upkeep {
    /// In the order they run.
    pub const ALL: [Self; 2] = [Self::Compress, Self::Cleanup];

    /// The command that does it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Compress => "compress",
            Self::Cleanup => "cleanup",
        }
    }

    /// The line that a run writes to the log once it is done. `due` reads it back.
    pub fn done(self) -> &'static str {
        match self {
            Self::Compress => "maintenance: compress done",
            Self::Cleanup => "maintenance: cleanup done",
        }
    }

    /// How many days one run of it lasts for. `cleanup` lists the whole repository, so it is rare.
    fn every_days(self) -> i64 {
        match self {
            Self::Compress => 1,
            Self::Cleanup => 7,
        }
    }

    /// Whether the hour has come and no run of the last [`Self::every_days`] days, today included, has
    /// done it. `now` is local time.
    pub fn due(self, runs: &[LoggedRun], now: NaiveDateTime, from: Hour) -> bool {
        let days_ago = |started: NaiveDateTime| (now.date() - started.date()).num_days();
        let recent = |started| (0..self.every_days()).contains(&days_ago(started));
        now.hour() >= from.0.into()
            && !runs
                .iter()
                .any(|run| run.started.is_some_and(recent) && run.output.lines().any(|line| line == self.done()))
    }
}

/// Hours between runs. It divides the day, so runs fall at the same times every day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Every(u8);

impl Every {
    pub fn hours(self) -> u8 {
        self.0
    }

    /// The hour of the last scheduled run of a day.
    pub fn last_hour(self) -> u8 {
        24 - self.0
    }

    /// The `StartCalendarInterval` value, which unlike `StartInterval` catches up after sleep.
    fn calendar(self) -> String {
        let time = |hour: String| format!("<dict>{hour}<key>Minute</key><integer>0</integer></dict>");
        if self.0 == 1 {
            return format!("  {}\n", time(String::new()));
        }
        let times: String = (0..24)
            .step_by(self.0.into())
            .map(|hour| format!("    {}\n", time(format!("<key>Hour</key><integer>{hour}</integer>"))))
            .collect();
        format!("  <array>\n{times}  </array>\n")
    }
}

impl FromStr for Every {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.parse()
            .ok()
            .filter(|hours| matches!(hours, 1 | 2 | 3 | 4 | 6 | 8 | 12 | 24))
            .map(Self)
            .ok_or_else(|| "expected 1, 2, 3, 4, 6, 8, 12 or 24 hours".into())
    }
}

fn string(text: &str) -> String {
    let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!("<string>{escaped}</string>")
}

/// The property list of an agent that runs `command` and appends its output to `log`.
pub fn agent(command: &[String], log: &str, every: Every) -> String {
    let arguments: String = command.iter().map(|argument| format!("    {}\n", string(argument))).collect();
    let (log, calendar) = (string(log), every.calendar());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<!-- Written by `chronocopy schedule install`, which replaces it. -->
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
{arguments}  </array>
  <key>StartCalendarInterval</key>
{calendar}  <key>StandardOutPath</key>
  {log}
  <key>StandardErrorPath</key>
  {log}
  <key>ProcessType</key>
  <string>Background</string>
</dict>
</plist>
"#
    )
}

/// Where the agent file says that the output goes: the inverse of `agent`. `None` if it says nothing.
pub fn log_path(plist: &str) -> Option<String> {
    string_after(plist, "StandardOutPath")
}

/// The program that the agent file says it runs. `None` if it names none.
pub fn program(plist: &str) -> Option<String> {
    string_after(plist, "ProgramArguments")
}

/// The first string after `key`, unescaped.
fn string_after(plist: &str, key: &str) -> Option<String> {
    let after = &plist[plist.find(&format!("<key>{key}</key>"))?..];
    let start = after.find("<string>")? + "<string>".len();
    let text = &after[start..start + after[start..].find("</string>")?];
    Some(text.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
}

/// How a scheduled run ended, by what it wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunOutcome {
    Ok,
    /// A line starts with `warning:`.
    Warnings,
    /// A line starts with `error:`.
    Failed,
}

/// One run in the log.
#[derive(Debug, PartialEq, Eq)]
pub struct LoggedRun {
    /// Local time of the `--- ` line; none for text before the first one.
    pub started: Option<NaiveDateTime>,
    pub output: String,
    pub outcome: RunOutcome,
}

/// The time of a `--- <local time>` line, which `backup --timestamp` prints at the start of a run.
pub fn stamp(line: &str) -> Option<NaiveDateTime> {
    line.strip_prefix("--- ").and_then(|time| NaiveDateTime::parse_from_str(time, "%Y-%m-%d %H:%M:%S").ok())
}

/// The runs in the log, oldest first. A run starts at a [`stamp`] line and lasts until the next one.
pub fn runs(log: &str) -> Vec<LoggedRun> {
    let mut runs: Vec<(Option<NaiveDateTime>, Vec<&str>)> = vec![];
    for line in log.lines() {
        match (stamp(line), runs.last_mut()) {
            (None, Some((_, lines))) => lines.push(line),
            (None, None) => runs.push((None, vec![line])),
            (started @ Some(_), _) => runs.push((started, vec![])),
        }
    }
    let outcome = |lines: &[&str]| {
        let any = |prefix| lines.iter().any(|line| line.starts_with(prefix));
        if any("error:") {
            RunOutcome::Failed
        } else if any("warning:") {
            RunOutcome::Warnings
        } else {
            RunOutcome::Ok
        }
    };
    runs.into_iter()
        .map(|(started, lines)| LoggedRun { started, outcome: outcome(&lines), output: lines.join("\n") })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "old output\n--- 2026-12-21 09:00:00\nCopied: 0 files\nNothing changed.\n\
                       --- 2026-12-21 10:00:00\nerror: share not reachable\n\
                       --- 2026-12-21 11:00:00\nwarning: skipped\nCopied: 1 file\n--- not a time\n";

    #[test]
    fn the_log_splits_into_runs() {
        let found = runs(LOG);
        let outcomes: Vec<_> = found.iter().map(|run| run.outcome).collect();
        assert_eq!(outcomes, [RunOutcome::Ok, RunOutcome::Ok, RunOutcome::Failed, RunOutcome::Warnings]);
        assert_eq!(found[0].started, None);
        assert_eq!(found[0].output, "old output");
        assert_eq!(found[1].started.unwrap().to_string(), "2026-12-21 09:00:00");
        assert_eq!(found[1].output, "Copied: 0 files\nNothing changed.");
        assert_eq!(found[3].output, "warning: skipped\nCopied: 1 file\n--- not a time");
    }

    #[test]
    fn an_empty_log_has_no_runs() {
        assert!(runs("").is_empty());
        assert_eq!(runs("--- 2026-12-21 09:00:00\n").len(), 1);
    }

    /// A time on a day of December 2026.
    fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
        chrono::NaiveDate::from_ymd_opt(2026, 12, day).unwrap().and_hms_opt(hour, minute, 0).unwrap()
    }

    #[test]
    fn upkeep_is_due_once_its_last_run_is_old_enough() {
        let (now, from) = (at(22, 12, 0), Hour(0));
        let ran = |day: u32, line: &str| runs(&format!("--- 2026-12-{day:02} 23:00:00\nCopied: 0 files\n{line}\n"));
        let due = |upkeep: Upkeep, day, line: &str| upkeep.due(&ran(day, line), now, from);
        let (compress, cleanup) = (Upkeep::Compress, Upkeep::Cleanup);

        assert!(compress.due(&[], now, from) && cleanup.due(&runs("old output\n"), now, from));
        assert!(!due(compress, 22, compress.done()));
        assert!(due(compress, 21, compress.done()));
        assert!(!due(cleanup, 16, cleanup.done()), "six days ago");
        assert!(due(cleanup, 15, cleanup.done()), "seven days ago");
        assert!(due(cleanup, 22, compress.done()), "each has its own line");
        assert!(due(compress, 22, &format!("old version   docs/{}", compress.done())), "only a whole line counts");
    }

    #[test]
    fn upkeep_waits_for_its_hour() {
        let nine: Hour = Hour::DEFAULT.parse().unwrap();
        for upkeep in Upkeep::ALL {
            let due = |hour, minute| upkeep.due(&[], at(22, hour, minute), nine);
            assert!(!due(0, 0) && !due(8, 59));
            assert!(due(9, 0) && due(18, 30), "a run that comes late still does it");
        }
        assert_eq!(["0", "23"].map(|hour| hour.parse().map(Hour::get)), [Ok(0), Ok(23)]);
        for wrong in ["24", "-1", "13:00", ""] {
            assert!(wrong.parse::<Hour>().is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_agent_tells_from_which_hour_it_maintains() {
        let command = |extra: &[&str]| {
            let command: Vec<String> = ["/x", "backup"].iter().chain(extra).map(ToString::to_string).collect();
            agent(&command, "/log", Every(1))
        };
        assert_eq!(maintenance_hour(&command(&[MAINTAIN, "13"])), Some(Hour(13)));
        assert_eq!(maintenance_hour(&command(&["--no-progress"])), None);
    }

    #[test]
    fn an_error_wins_over_a_warning() {
        assert_eq!(runs("--- 2026-12-21 09:00:00\nwarning: a\nerror: b\n")[0].outcome, RunOutcome::Failed);
    }

    #[test]
    fn the_agent_names_its_log() {
        let text = agent(&["/x".into()], "/a & <b>/log", Every(1));
        assert_eq!(log_path(&text).as_deref(), Some("/a & <b>/log"));
        assert_eq!(log_path("<plist/>"), None);
        assert_eq!(log_path("<key>StandardOutPath</key>"), None);
    }

    #[test]
    fn the_agent_names_its_program() {
        let text = agent(&["/a & <b>/chronocopy".into(), "backup".into()], "/log", Every(1));
        assert_eq!(program(&text).as_deref(), Some("/a & <b>/chronocopy"));
        assert_eq!(program("<plist/>"), None);
    }

    #[test]
    fn only_hours_that_divide_the_day_are_accepted() {
        for good in ["1", "4", "24"] {
            assert!(good.parse::<Every>().is_ok(), "{good}");
        }
        for bad in ["0", "5", "48", "-1", "4h", ""] {
            assert!(bad.parse::<Every>().is_err(), "{bad}");
        }
    }

    #[test]
    fn the_times_cover_the_day() {
        assert_eq!(Every(1).calendar(), "  <dict><key>Minute</key><integer>0</integer></dict>\n");
        let four = Every(4).calendar();
        assert_eq!(four.matches("<dict>").count(), 6);
        assert!(four.contains("<integer>20</integer>") && !four.contains("<integer>24</integer>"), "{four}");
    }

    #[test]
    fn paths_are_escaped() {
        let text = agent(&["/a & <b>/chronocopy".into()], "/log", Every(1));
        assert!(text.contains("<string>/a &amp; &lt;b&gt;/chronocopy</string>"), "{text}");
    }
}
