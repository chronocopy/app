//! Values that are validated once, where they enter the program.

use std::{fmt, str::FromStr};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, NaiveDateTime, SubsecRound, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use super::pattern::parents;

/// Implements `Display`, `FromStr` and string (de)serialization through `parse`.
macro_rules! string_type {
    ($name:ident) => {
        impl FromStr for $name {
            type Err = anyhow::Error;
            fn from_str(s: &str) -> Result<Self> {
                Self::parse(s)
            }
        }

        impl TryFrom<String> for $name {
            type Error = anyhow::Error;
            fn try_from(s: String) -> Result<Self> {
                Self::parse(&s)
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.to_string()
            }
        }

        impl schemars::JsonSchema for $name {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                stringify!($name).into()
            }
            fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
                String::json_schema(generator)
            }
        }
    };
}

macro_rules! display_inner {
    ($name:ident) => {
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.pad(&self.0)
            }
        }

        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    };
}

fn is_plain_name(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', '\0'])
}

/// Name of a configured source; also a folder name on the NAS.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SourceName(String);

impl SourceName {
    pub fn parse(s: &str) -> Result<Self> {
        ensure!(is_plain_name(s), "invalid source name {s:?}: use a plain name without slashes");
        Ok(Self(s.into()))
    }
}

string_type!(SourceName);
display_inner!(SourceName);

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct HostName(String);

impl HostName {
    pub fn parse(s: &str) -> Result<Self> {
        ensure!(is_plain_name(s) && Self::sanitize(s) == s, "invalid host name {s:?}");
        Ok(Self(s.into()))
    }

    /// Turns a machine name such as `Csaba's Mac.local` into a safe folder name.
    pub fn from_machine(name: &str) -> Result<Self> {
        Self::parse(&Self::sanitize(name.strip_suffix(".local").unwrap_or(name)))
    }

    fn sanitize(s: &str) -> String {
        s.chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect()
    }
}

string_type!(HostName);
display_inner!(HostName);

/// A `/`-separated path below a source root, which can never leave that root.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RelPath(String);

impl RelPath {
    pub fn parse(s: &str) -> Result<Self> {
        let safe = !s.contains('\0') && s.split('/').all(|part| !matches!(part, "" | "." | ".."));
        ensure!(safe, "unsafe relative path {s:?}");
        Ok(Self(s.into()))
    }

    /// The folder this file is counted in when folders are shown `level` deep; `None` is the source itself.
    pub fn folder(&self, level: usize) -> Option<Self> {
        // A leading part of a safe path is safe, so it needs no second check.
        parents(&self.0).take(level).last().map(|folder| Self(folder.into()))
    }
}

string_type!(RelPath);
display_inner!(RelPath);

/// How many files a backup stores at the same time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Jobs(u32);

impl Jobs {
    pub const ONE: Self = Self(1);

    pub fn new(count: u32) -> Result<Self> {
        ensure!((1..=16).contains(&count), "`jobs` must be from 1 to 16, not {count}");
        Ok(Self(count))
    }

    pub fn get(self) -> u32 {
        self.0
    }
}

impl Default for Jobs {
    fn default() -> Self {
        Self(4)
    }
}

/// BLAKE3 of a file's content.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ContentHash([u8; 32]);

impl ContentHash {
    pub fn parse(s: &str) -> Result<Self> {
        let hash = blake3::Hash::from_hex(s).with_context(|| format!("invalid hash {s:?}"))?;
        Ok(Self(*hash.as_bytes()))
    }

    pub fn hex(&self) -> String {
        blake3::Hash::from(self.0).to_hex().to_string()
    }
}

impl From<blake3::Hash> for ContentHash {
    fn from(hash: blake3::Hash) -> Self {
        Self(*hash.as_bytes())
    }
}

impl Ord for ContentHash {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.cmp(&other.0)
    }
}

impl PartialOrd for ContentHash {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&self.hex())
    }
}

impl fmt::Debug for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ContentHash({})", &self.hex()[..8])
    }
}

string_type!(ContentHash);

/// The UTC start time of a backup run, to the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SnapshotId(DateTime<Utc>);

impl SnapshotId {
    // Dashes instead of colons: SMB file names do not allow colons.
    const FORMAT: &str = "%Y-%m-%dT%H-%M-%SZ";

    pub fn at(time: DateTime<Utc>) -> Self {
        Self(time.trunc_subsecs(0))
    }

    pub fn parse(s: &str) -> Result<Self> {
        let Ok(time) = NaiveDateTime::parse_from_str(s, Self::FORMAT) else { bail!("invalid snapshot id {s:?}") };
        Ok(Self(time.and_utc()))
    }

    pub fn time(&self) -> DateTime<Utc> {
        self.0
    }

    pub fn next(&self) -> Self {
        Self(self.0 + TimeDelta::seconds(1))
    }
}

impl fmt::Display for SnapshotId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&self.0.format(Self::FORMAT).to_string())
    }
}

string_type!(SnapshotId);

/// Where a file's content lives in the repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Store {
    /// Content-addressed, keeps history.
    Object,
    /// Large file: one current copy, no history.
    Current,
    /// A symbolic link: its target is in the manifest, nothing is stored.
    Link,
}

/// The `rwx` bits of a file. Anything above them, such as setuid, is dropped on the way in, also
/// when it comes from a manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "u32", into = "u32")]
pub struct FileMode(u32);

impl FileMode {
    pub fn bits(self) -> u32 {
        self.0
    }
}

impl From<u32> for FileMode {
    fn from(mode: u32) -> Self {
        Self(mode & 0o777)
    }
}

impl From<FileMode> for u32 {
    fn from(mode: FileMode) -> Self {
        mode.0
    }
}

/// Octal, as `chmod` takes it.
impl fmt::Display for FileMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:03o}", self.0)
    }
}

/// Identity of a backed-up file.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FileKey {
    pub source: SourceName,
    pub path: RelPath,
}

impl FileKey {
    pub fn new(source: SourceName, path: RelPath) -> Self {
        Self { source, path }
    }
}

impl fmt::Display for FileKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.source, self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_path_cannot_leave_its_root() {
        for bad in ["", "/etc/passwd", "../x", "a/../../x", "a//b", "a/.", "a/"] {
            assert!(RelPath::parse(bad).is_err(), "{bad}");
        }
        assert!(RelPath::parse("a/..b/c .txt").is_ok());
    }

    #[test]
    fn folder_a_file_is_counted_in() {
        let folder = |path, level| RelPath::parse(path).unwrap().folder(level).map(String::from);
        assert_eq!(folder("a/b/c.txt", 0), None);
        assert_eq!(folder("a/b/c.txt", 1).as_deref(), Some("a"));
        assert_eq!(folder("a/b/c.txt", 2).as_deref(), Some("a/b"));
        assert_eq!(folder("a/b/c.txt", 9).as_deref(), Some("a/b"));
        assert_eq!(folder("c.txt", 1), None);
    }

    #[test]
    fn file_mode_keeps_only_permission_bits() {
        assert_eq!(FileMode::from(0o104_755).to_string(), "755");
        let parsed: FileMode = serde_json::from_str(&0o4600.to_string()).unwrap();
        assert_eq!(parsed.bits(), 0o600);
    }

    #[test]
    fn host_name_is_sanitized() {
        assert_eq!(HostName::from_machine("Csaba's Mac.local").unwrap().as_str(), "Csaba-s-Mac");
        assert!(HostName::from_machine("..").is_err());
    }

    #[test]
    fn snapshot_id_round_trips() {
        let id = SnapshotId::parse("2026-12-20T14-30-00Z").unwrap();
        assert_eq!(id.to_string(), "2026-12-20T14-30-00Z");
        assert_eq!(id.next().to_string(), "2026-12-20T14-30-01Z");
    }
}
