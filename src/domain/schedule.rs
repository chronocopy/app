//! The scheduled backup: how often it runs, and the launchd agent that says so.

use std::str::FromStr;

use chrono::NaiveDateTime;
use schemars::JsonSchema;
use serde::Serialize;

/// The name launchd knows the agent by.
pub const LABEL: &str = "com.chronocopy.backup";

/// Hours between runs. It divides the day, so runs fall at the same times every day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Every(u8);

impl Every {
    pub fn hours(self) -> u8 {
        self.0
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
