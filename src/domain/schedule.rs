//! The scheduled backup: how often it runs, and the launchd agent that says so.

use std::str::FromStr;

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

#[cfg(test)]
mod tests {
    use super::*;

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
