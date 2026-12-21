//! Durations as people write them: `500ms`, `30s`, `90m`, `26h`, `2d`. A bare number is seconds.

use std::time::Duration;

pub fn parse(text: &str) -> Result<Duration, String> {
    let split = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let number: u64 = number.parse().map_err(|_| format!("invalid duration {text:?}"))?;
    let seconds = |factor: u64| Duration::from_secs(number.saturating_mul(factor));
    match unit {
        "ms" => Ok(Duration::from_millis(number)),
        "" | "s" => Ok(seconds(1)),
        "m" => Ok(seconds(60)),
        "h" => Ok(seconds(3600)),
        "d" => Ok(seconds(86400)),
        _ => Err(format!("invalid duration {text:?}: use ms, s, m, h or d")),
    }
}

/// The largest unit that divides it exactly, so a limit reads as it was typed: `26h` stays `26h`.
pub fn exact(duration: Duration) -> String {
    let seconds = duration.as_secs();
    [(86400, "d"), (3600, "h"), (60, "m")]
        .into_iter()
        .find(|(unit, _)| seconds >= *unit && seconds.is_multiple_of(*unit))
        .map_or_else(|| format!("{seconds}s"), |(unit, name)| format!("{}{name}", seconds / unit))
}

/// The largest whole unit, rounded down, for an age: `3d`, `1h`, `5m` or `40s`.
pub fn format(duration: Duration) -> String {
    let seconds = duration.as_secs();
    [(86400, "d"), (3600, "h"), (60, "m")]
        .into_iter()
        .find(|(unit, _)| seconds >= *unit)
        .map_or_else(|| format!("{seconds}s"), |(unit, name)| format!("{}{name}", seconds / unit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_print_in_their_largest_whole_unit() {
        let seconds = |n| format(Duration::from_secs(n));
        assert_eq!(
            [seconds(0), seconds(59), seconds(60), seconds(7200), seconds(93_600), seconds(259_200)],
            ["0s", "59s", "1m", "2h", "1d", "3d"]
        );
    }

    #[test]
    fn a_limit_reads_as_it_was_typed() {
        let exact = |n| exact(Duration::from_secs(n));
        assert_eq!(
            [exact(93_600), exact(5400), exact(172_800), exact(90), exact(0)],
            ["26h", "90m", "2d", "90s", "0s"]
        );
    }

    #[test]
    fn durations_take_ms_s_m_h_and_d() {
        assert_eq!(parse("30s").unwrap(), Duration::from_secs(30));
        assert_eq!(parse("500ms").unwrap(), Duration::from_millis(500));
        assert_eq!(parse("2m").unwrap(), Duration::from_secs(120));
        assert_eq!(parse("26h").unwrap(), Duration::from_secs(93_600));
        assert_eq!(parse("2d").unwrap(), Duration::from_secs(172_800));
        assert_eq!(parse("7").unwrap(), Duration::from_secs(7));
        for bad in ["", "s", "5w", "-1", "1.5s", "10 s"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
