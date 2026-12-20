//! Parsing and printing byte sizes, and the large-file rule built on them.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};

use super::types::{RelPath, Store};

const UNITS: [(&str, u64); 9] = [
    ("", 1),
    ("B", 1),
    ("KB", 1000),
    ("MB", 1000_u64.pow(2)),
    ("GB", 1000_u64.pow(3)),
    ("TB", 1000_u64.pow(4)),
    ("KIB", 1024),
    ("MIB", 1024_u64.pow(2)),
    ("GIB", 1024_u64.pow(3)),
];

/// `KB`/`MB`/`GB` are powers of 1000, `KiB`/`MiB`/`GiB` powers of 1024, a bare number is bytes.
pub fn parse(text: &str) -> Result<u64> {
    let text = text.trim();
    let split = text.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let number: f64 = number.parse().with_context(|| format!("invalid size {text:?}"))?;
    let unit = unit.trim().to_ascii_uppercase();
    let Some((_, factor)) = UNITS.iter().find(|(name, _)| *name == unit) else {
        bail!("invalid size {text:?}: use B, KB, MB, GB, TB, KiB, MiB or GiB")
    };
    Ok((number * *factor as f64).round() as u64)
}

pub fn format(bytes: u64) -> String {
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.0;
    let mut units = ["KB", "MB", "GB", "TB"].into_iter();
    let mut unit = units.next().unwrap_or_default();
    while value >= 999.95 {
        let Some(next) = units.next() else { break };
        (value, unit) = (value / 1000.0, next);
    }
    format!("{value:.1} {unit}")
}

/// Which files are too large to keep history for.
#[derive(Debug, Clone)]
pub struct LargeFiles {
    pub default_limit: u64,
    /// Keyed by lowercase extension; `0` means always current-only.
    pub by_extension: BTreeMap<String, u64>,
}

impl Default for LargeFiles {
    fn default() -> Self {
        Self { default_limit: 100_000_000, by_extension: BTreeMap::new() }
    }
}

impl LargeFiles {
    pub fn store_for(&self, path: &RelPath, size: u64) -> Store {
        let name = path.as_str().rsplit('/').next().unwrap_or_default();
        let limit = name
            .rsplit_once('.')
            .and_then(|(_, extension)| self.by_extension.get(&extension.to_lowercase()))
            .copied()
            .unwrap_or(self.default_limit);
        if limit == 0 || size > limit { Store::Current } else { Store::Object }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(parse("100MB").unwrap(), 100_000_000);
        assert_eq!(parse("1 GiB").unwrap(), 1_073_741_824);
        assert_eq!(parse("1.5kb").unwrap(), 1500);
        assert_eq!(parse("0").unwrap(), 0);
        assert!(parse("10XB").is_err());
        assert!(parse("MB").is_err());
        assert_eq!(format(999), "999 B");
        assert_eq!(format(4_200_000_000), "4.2 GB");
        assert_eq!(format(999_999), "1.0 MB");
    }

    #[test]
    fn large_file_rule() {
        let rules = LargeFiles { default_limit: 100, by_extension: [("mov".into(), 50), ("iso".into(), 0)].into() };
        let store = |path, size| rules.store_for(&RelPath::parse(path).unwrap(), size);
        assert_eq!(store("a.txt", 100), Store::Object);
        assert_eq!(store("a.txt", 101), Store::Current);
        assert_eq!(store("dir.iso/a.MOV", 51), Store::Current);
        assert_eq!(store("a.iso", 0), Store::Current);
        assert_eq!(store("dir.iso/noext", 10), Store::Object);
    }
}
