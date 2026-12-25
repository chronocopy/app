//! Reading `config.toml` and resolving it into ready-to-use values.

use std::{
    collections::{BTreeMap, BTreeSet},
    env, fmt, fs,
    io::{ErrorKind, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{
    domain::{
        failure::{Code, Failure},
        pattern::Rules,
        size::{self, LargeFiles},
        smb::SmbAddress,
        types::{HostName, Jobs, RelPath, SourceName},
    },
    infra::sys,
};

/// A commented example with every setting.
pub const EXAMPLE: &str = include_str!("../../docs/example-config.toml");

/// The example, naming this Mac as `host`.
fn starter(host: &HostName) -> String {
    let named = format!("host = \"{host}\"   # this Mac's name in the backup");
    EXAMPLE.lines().map(|line| if line.starts_with(r#"# host = "my-mac""#) { &named } else { line }).fold(
        String::new(),
        |mut text, line| {
            text.push_str(line);
            text.push('\n');
            text
        },
    )
}

/// Writes a starter file for the user to edit. An existing file is never touched.
pub fn write_starter(path: &Path) -> Result<()> {
    let text = starter(&HostName::from_machine(&sys::host_name()?)?);
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).with_context(|| format!("cannot create {}", folder.display()))?;
    }
    // Private from the start, because an SMB password may be added to it.
    let mut file = match fs::File::options().write(true).create_new(true).mode(0o600).open(path) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => bail!(Failure::new(
            Code::Config,
            format!("{} already exists", path.display()),
            "Edit it, or pass --config to write another file.",
        )),
        file => file.with_context(|| format!("cannot create {}", path.display()))?,
    };
    file.write_all(text.as_bytes()).with_context(|| format!("cannot write {}", path.display()))
}

/// The configuration file as written.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfigFile {
    /// Folder of the repository on an already mounted share. Set this or `[smb]`.
    pub repo: Option<String>,
    /// Let chronocopy mount the share itself. Set this or `repo`.
    pub smb: Option<SmbFile>,
    /// Name of this Mac in the repository. Defaults to the machine's host name.
    pub host: Option<String>,
    /// How many files are copied by `backup`, or deleted by `cleanup`, `compress` and `purge`, at the same
    /// time, from 1 to 16 (default: 4). Commands that need every snapshot, except `check`, read as many at once.
    pub jobs: Option<u32>,
    /// Patterns excluded from every source.
    #[serde(default)]
    pub exclude: Vec<String>,
    /// Folders to back up without rules of their own; each is named after its last folder name, in lower case.
    #[serde(default)]
    pub folders: Vec<String>,
    /// Folders to back up with their own name and rules.
    #[serde(default, rename = "source")]
    pub sources: Vec<SourceFile>,
    #[serde(default)]
    pub large_files: LargeFilesFile,
    #[serde(default)]
    pub retention: RetentionFile,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceFile {
    /// Unique name; used in restore patterns and as a folder name.
    pub name: String,
    /// Folder to back up; `~` is your home folder.
    pub path: String,
    /// Only these are backed up (default: everything).
    #[serde(default)]
    pub include: Vec<String>,
    /// Never backed up; wins over `include`.
    #[serde(default)]
    pub exclude: Vec<String>,
    /// Also skip what the `.gitignore` files inside the folder ignore (default: false).
    #[serde(default)]
    pub gitignore: bool,
    /// Backed up even when a `.gitignore` ignores it; `exclude` still wins. Needs `gitignore = true`.
    #[serde(default)]
    pub gitignore_keep: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SmbFile {
    /// Server name or address, optionally `host:port`.
    pub host: String,
    pub share: String,
    pub user: String,
    /// Plain text; keep the file at mode 600.
    pub password: Secret,
    /// Folder inside the share that holds the repository (default: the share itself).
    #[serde(default)]
    pub path: String,
    /// Default: `~/.chronocopy/mnt/<share>`.
    pub mount_point: Option<String>,
    /// Default: `30s`.
    pub connect_timeout: Option<String>,
    /// Default: 3.
    pub retries: Option<u32>,
    /// Print connect and disconnect lines on stderr (default: false).
    #[serde(default)]
    pub verbose: bool,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LargeFilesFile {
    /// Files over this keep only one current copy (default: `100MB`).
    pub default_limit: Option<String>,
    /// Limits per extension; `0` means never keep history.
    #[serde(default)]
    pub by_extension: BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RetentionFile {
    /// Default for `cleanup --keep-days`.
    pub keep_days: Option<u32>,
    /// Default for `compress --after-days`.
    pub compress_after_days: Option<u32>,
}

// A password that cannot be printed by accident, also while the config is being read.
#[derive(Clone, Deserialize, JsonSchema)]
#[serde(transparent)]
#[schemars(inline)]
pub struct Secret(String);

impl Secret {
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("********")
    }
}

#[derive(Debug, Clone)]
pub struct Smb {
    pub address: SmbAddress,
    pub password: Secret,
    /// Folder inside the share.
    pub path: Option<RelPath>,
    pub mount_point: PathBuf,
    pub connect_timeout: Duration,
    pub retries: u32,
    pub verbose: bool,
}

#[derive(Debug, Clone)]
pub enum Location {
    /// A path that is already mounted; chronocopy never mounts or unmounts it.
    Path(PathBuf),
    Smb(Smb),
}

#[derive(Debug, Clone)]
pub struct Source {
    pub name: SourceName,
    pub path: PathBuf,
    pub include: Vec<String>,
    /// Global excludes first.
    pub exclude: Vec<String>,
    /// The keep list, if the source obeys `.gitignore` files.
    pub gitignore: Option<Vec<String>>,
    pub rules: Rules,
}

impl Source {
    /// The configured source called `name`.
    pub fn find<'a>(sources: &'a [Self], name: &SourceName) -> Option<&'a Self> {
        sources.iter().find(|source| &source.name == name)
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub location: Location,
    pub host: HostName,
    pub jobs: Jobs,
    pub sources: Vec<Source>,
    pub large: LargeFiles,
    pub keep_days: Option<u32>,
    pub compress_after_days: Option<u32>,
    /// Set when the file holds a password that others can read.
    pub warning: Option<String>,
}

/// The error for a config file that is not there.
pub fn missing(path: &Path) -> Failure {
    Failure::new(
        Code::Config,
        format!("no config file at {}", path.display()),
        "Create one with `chronocopy config init`.",
    )
}

pub fn default_path() -> Result<PathBuf> {
    Ok(home()?.join(".config/chronocopy/config.toml"))
}

pub(super) fn home() -> Result<PathBuf> {
    env::var_os("HOME").map(PathBuf::from).context("HOME is not set")
}

/// A path as typed: absolute, or below the home folder with `~`.
pub fn expand(path: &str) -> Result<PathBuf> {
    let expanded = match path.strip_prefix('~') {
        Some("") => home()?,
        Some(rest) if rest.starts_with('/') => home()?.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(path),
    };
    ensure!(expanded.is_absolute(), "path {path:?} must be absolute or start with ~/");
    Ok(expanded)
}

/// The source name of a plain folder: its last part, in lower case. Empty when there is none.
fn plain_name(path: &str) -> Result<String> {
    Ok(expand(path)?.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default())
}

fn duration(text: &str) -> Result<Duration> {
    crate::domain::duration::parse(text).map_err(anyhow::Error::msg)
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let failure = |message: String| {
            let hint = "Fix the file, then run `chronocopy config check`.";
            Failure::new(Code::Config, format!("config {}: {message}", path.display()), hint)
        };
        let text = fs::read_to_string(path).map_err(|error| match error.kind() {
            ErrorKind::NotFound => missing(path),
            _ => failure(error.to_string()),
        })?;
        let file: ConfigFile = toml::from_str(&text).map_err(|error| failure(describe(&text, &error)))?;
        let has_password = file.smb.is_some();
        let mut config = Self::resolve(file).map_err(|error| failure(format!("{error:#}")))?;

        let mode = fs::metadata(path)?.permissions().mode();
        if has_password && mode & 0o077 != 0 {
            config.warning =
                Some(format!("others can read the password in {0}; run `chmod 600 '{0}'`", path.display()));
        }
        Ok(config)
    }

    fn resolve(file: ConfigFile) -> Result<Self> {
        let location = match (file.repo, file.smb) {
            (Some(repo), None) => Location::Path(expand(&repo)?),
            (None, Some(smb)) => Location::Smb(Smb::resolve(smb)?),
            _ => bail!("set either `repo` or `[smb]`, not both"),
        };
        let host = match file.host {
            Some(host) => HostName::from_machine(&host)?,
            None => HostName::from_machine(&sys::host_name()?)?,
        };

        let jobs = file.jobs.map(Jobs::new).transpose()?.unwrap_or_default();

        ensure!(!file.folders.is_empty() || !file.sources.is_empty(), "add `folders` or at least one [[source]]");
        let plain = file
            .folders
            .into_iter()
            .map(|path| {
                let (include, exclude, gitignore_keep) = Default::default();
                Ok(SourceFile { name: plain_name(&path)?, path, include, exclude, gitignore: false, gitignore_keep })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut names = BTreeSet::new();
        let sources = plain
            .into_iter()
            .chain(file.sources)
            .map(|source| {
                let name = SourceName::parse(&source.name)
                    .with_context(|| format!("{:?}: use a [[source]] with a plain `name`", source.path))?;
                ensure!(
                    names.insert(name.clone()),
                    "two sources are named {name} (see {:?}): give one a [[source]] with a different `name`",
                    source.path
                );
                let exclude: Vec<String> = file.exclude.iter().cloned().chain(source.exclude).collect();
                ensure!(
                    source.gitignore || source.gitignore_keep.is_empty(),
                    "source {name}: `gitignore_keep` needs `gitignore = true`"
                );
                let gitignore = source.gitignore.then_some(source.gitignore_keep);
                let rules = Rules::new(&source.include, &exclude, gitignore.as_deref())?;
                let path = expand(&source.path)?;
                Ok(Source { path, name, include: source.include, exclude, gitignore, rules })
            })
            .collect::<Result<Vec<_>>>()?;

        if let Location::Path(repo) = &location
            && let Some(source) = sources.iter().find(|source| repo.starts_with(&source.path))
        {
            bail!("the repository {} is inside source {}", repo.display(), source.name);
        }

        let mut large = LargeFiles::default();
        if let Some(limit) = &file.large_files.default_limit {
            large.default_limit = size::parse(limit)?;
        }
        for (extension, limit) in &file.large_files.by_extension {
            large.by_extension.insert(extension.trim_start_matches('.').to_lowercase(), size::parse(limit)?);
        }

        let RetentionFile { keep_days, compress_after_days } = file.retention;
        Ok(Self { location, host, jobs, sources, large, keep_days, compress_after_days, warning: None })
    }
}

impl Smb {
    fn resolve(file: SmbFile) -> Result<Self> {
        ensure!(!file.host.contains(['/', '@']), "smb.host is a server name, without smb:// or a user");
        ensure!(!file.share.is_empty() && !file.share.contains('/'), "smb.share is a single share name");
        let mount_point = match &file.mount_point {
            Some(point) => expand(point)?,
            None => home()?.join(".chronocopy/mnt").join(&file.share),
        };
        let inside = file.path.trim_matches('/');
        Ok(Self {
            address: SmbAddress { host: file.host, share: file.share, user: file.user },
            password: file.password,
            path: (!inside.is_empty()).then(|| RelPath::parse(inside)).transpose()?,
            mount_point,
            connect_timeout: duration(file.connect_timeout.as_deref().unwrap_or("30s"))?,
            retries: file.retries.unwrap_or(3),
            verbose: file.verbose,
        })
    }
}

/// A TOML error without the offending line, which might hold the password.
fn describe(text: &str, error: &toml::de::Error) -> String {
    let Some(span) = error.span() else { return "invalid TOML".into() };
    let before = &text[..span.start.min(text.len())];
    let number = before.matches('\n').count() + 1;
    let line = text.lines().nth(number - 1).unwrap_or_default();
    if line.contains("password") {
        format!("line {number}: invalid password entry")
    } else {
        format!("line {number}: {}", error.message())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(text: &str) -> Result<Config> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("config.toml");
        fs::write(&path, text)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        Config::load(&path)
    }

    const SMB: &str = r#"
        host = "Mac Mini.local"
        exclude = ["**/.DS_Store"]
        [smb]
        host = "nas.local"
        share = "backup"
        user = "csaba"
        password = "s3cret"
        path = "chronocopy"
        connect_timeout = "5s"
        [[source]]
        name = "dev"
        path = "~/Development"
        exclude = ["node_modules"]
        [large_files.by_extension]
        MOV = "50MB"
    "#;

    #[test]
    fn jobs_is_4_unless_set_from_1_to_16() {
        let jobs = |line: &str| {
            load(&format!("repo = '/Volumes/backup/repo'\nfolders = ['~/Documents']\n{line}")).map(|c| c.jobs.get())
        };
        assert_eq!(jobs("").unwrap(), 4);
        assert_eq!(jobs("jobs = 1").unwrap(), 1);
        assert_eq!(jobs("jobs = 16").unwrap(), 16);
        for wrong in ["jobs = 0", "jobs = 17"] {
            let error = format!("{:#}", jobs(wrong).unwrap_err());
            assert!(error.contains("`jobs` must be from 1 to 16"), "{error}");
        }
        assert!(jobs("jobs = -1").is_err());
    }

    #[test]
    fn resolves_the_smb_form_and_warns_about_permissions() {
        let config = load(SMB).unwrap();
        assert_eq!(config.host.as_str(), "Mac-Mini");
        assert_eq!(config.sources[0].exclude, ["**/.DS_Store", "node_modules"]);
        assert!(config.sources[0].path.ends_with("Development"));
        assert_eq!(config.large.by_extension["mov"], 50_000_000);
        assert!(config.warning.unwrap().contains("chmod 600"));
        let Location::Smb(smb) = config.location else { panic!("expected smb") };
        assert!(smb.mount_point.ends_with(".chronocopy/mnt/backup"));
        assert_eq!(smb.connect_timeout, Duration::from_secs(5));
        assert!(!smb.verbose, "quiet by default");
        assert!(!format!("{smb:?}").contains("s3cret"));
    }

    #[test]
    fn smb_verbose_is_read() {
        let config = load(&SMB.replacen(r#"connect_timeout = "5s""#, "verbose = true", 1)).unwrap();
        let Location::Smb(smb) = config.location else { panic!("expected smb") };
        assert!(smb.verbose);
    }

    #[test]
    fn errors_never_show_the_password() {
        for broken in [r#"password = 12345"#, r#"password = "12345"#] {
            let error = load(&SMB.replace(r#"password = "s3cret""#, broken)).unwrap_err().to_string();
            assert!(!error.contains("12345"), "{error}");
        }
    }

    #[test]
    fn the_starter_loads_and_names_this_mac() {
        let host = HostName::parse("some-mac").unwrap();
        let config = load(&starter(&host)).unwrap();
        assert_eq!(config.host, host);
        assert_eq!(config.sources.len(), 2);
    }

    #[test]
    fn paths_are_absolute_or_start_with_the_home_folder() {
        let home = home().unwrap();
        assert_eq!(expand("~").unwrap(), home);
        assert_eq!(expand("~/x/y").unwrap(), home.join("x/y"));
        assert_eq!(expand("/abs/path").unwrap(), PathBuf::from("/abs/path"));
        for bad in ["~bob/x", "relative/path", ""] {
            assert!(expand(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn smb_settings_are_checked() {
        for (from, to) in [
            (r#"host = "nas.local""#, r#"host = "smb://nas.local""#),
            (r#"host = "nas.local""#, r#"host = "csaba@nas.local""#),
            (r#"share = "backup""#, r#"share = "back/up""#),
            (r#"share = "backup""#, r#"share = """#),
            (r#"path = "chronocopy""#, r#"path = "../x""#),
            (r#"connect_timeout = "5s""#, r#"connect_timeout = "5w""#),
        ] {
            assert!(load(&SMB.replacen(from, to, 1)).is_err(), "{to}");
        }
        let both = format!("repo = \"/r\"\n{SMB}");
        assert!(load(&both.replacen(r#"host = "Mac Mini.local""#, "", 1)).is_err(), "repo and smb together");
    }

    #[test]
    fn the_password_is_hidden_in_the_raw_file_too() {
        let file: ConfigFile = toml::from_str(SMB).unwrap();
        assert!(!format!("{file:?}").contains("s3cret"));
    }

    #[test]
    fn plain_folders_are_named_after_their_last_part() {
        let text = "repo = \"/r\"\nexclude = [\"*.log\"]\nfolders = [\"~/Pictures/\", \"/tmp/Docs\"]\n";
        let config = load(&format!("{text}[[source]]\nname = \"dev\"\npath = \"/tmp/dev\"\n")).unwrap();
        let names: Vec<_> = config.sources.iter().map(|source| source.name.as_str()).collect();
        assert_eq!(names, ["pictures", "docs", "dev"], "folders first");
        assert!(config.sources[0].path.is_absolute() && config.sources[0].path.ends_with("Pictures"));
        assert_eq!(config.sources[1].exclude, ["*.log"]);
        assert!(config.sources[1].gitignore.is_none() && config.sources[1].include.is_empty());
        assert!(load("repo = \"/r\"\nfolders = [\"~\"]\n").is_ok(), "the home folder is named after itself");
    }

    #[test]
    fn plain_folder_names_must_be_unique_and_usable() {
        let clash = load("repo = \"/r\"\nfolders = [\"/a/src\", \"/b/Src\"]\n").unwrap_err().to_string();
        assert!(clash.contains("two sources are named src") && clash.contains("[[source]]"), "{clash}");
        assert!(load("repo = \"/r\"\nfolders = [\"/tmp/Dev\"]\n[[source]]\nname = \"dev\"\npath = \"/x\"\n").is_err());
        assert!(load("repo = \"/r\"\nfolders = [\"/\"]\n").is_err(), "no last part");
        assert!(load("repo = \"/r\"\nfolders = [\"docs\"]\n").is_err(), "relative");
        assert!(load("repo = \"/tmp/a/repo\"\nfolders = [\"/tmp/a\"]\n").is_err(), "repo inside folder");
        assert!(load("repo = \"/r\"\nfolders = []\n").is_err(), "nothing to back up");
    }

    #[test]
    fn rejects_mistakes() {
        let source = "[[source]]\nname = \"a\"\npath = \"/tmp/a\"\n";
        assert!(load(source).is_err(), "no location");
        assert!(load("repo = \"/r\"\n").is_err(), "no source");
        assert!(load(&format!("repo = \"/r\"\n{source}{source}")).is_err(), "duplicate source");
        assert!(load(&format!("repo = \"/r\"\nexcludes = []\n{source}")).is_err(), "typo");
        assert!(load(&format!("repo = \"/tmp/a/repo\"\n{source}")).is_err(), "repo inside source");
        assert!(load(&format!("repo = \"/r\"\n{source}")).is_ok());
        assert!(load(&format!("repo = \"/r\"\n{source}gitignore_keep = [\".env\"]\n")).is_err(), "keep alone");
        assert!(load(&format!("repo = \"/r\"\n{source}gitignore = true\ngitignore_keep = [\".env\"]\n")).is_ok());
    }
}
