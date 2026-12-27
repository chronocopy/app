//! A throw-away world: source folders, a "NAS" folder and a config, all in a temporary folder.
#![allow(dead_code)] // each test binary uses its own part

use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

use chrono::{DateTime, Days, Local, Utc};
use chronocopy::{
    commands::{backup, session::Session},
    domain::attributes::is_recorded,
    infra::config::Config,
    infra::interrupt::Interrupt,
};
use serde_json::Value;
use tempfile::TempDir;

pub struct Env {
    folder: TempDir,
    /// A repository somewhere other than the `nas` folder, such as on a mounted share.
    repo: Option<PathBuf>,
}

pub struct Run {
    pub code: i32,
    pub out: String,
    pub err: String,
}

impl Run {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.out).unwrap_or_else(|error| panic!("{error}: {}{}", self.out, self.err))
    }

    #[track_caller]
    pub fn exits(self, code: i32) -> Self {
        assert_eq!(self.code, code, "stdout: {}\nstderr: {}", self.out, self.err);
        self
    }
}

impl Env {
    /// Two sources, `docs` and `dev`, and an initialised repository.
    pub fn new() -> Self {
        Self::build(None)
    }

    /// Like `new`, with the repository at `repo` instead of in the `nas` folder.
    pub fn on(repo: &Path) -> Self {
        Self::build(Some(repo.into()))
    }

    fn build(repo: Option<PathBuf>) -> Self {
        let env = Self { folder: tempfile::tempdir().unwrap(), repo };
        for folder in ["docs", "dev", "nas"] {
            fs::create_dir(env.path(folder)).unwrap();
        }
        env.configure("");
        env.run(&["repo", "init"]).exits(0);
        env
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        fs::canonicalize(self.folder.path()).unwrap().join(relative)
    }

    pub fn repo(&self) -> PathBuf {
        self.repo.clone().unwrap_or_else(|| self.path("nas/repo"))
    }

    pub fn configure(&self, extra: &str) {
        self.configure_as("testmac", extra);
    }

    pub fn configure_as(&self, host: &str, extra: &str) {
        let text = format!(
            "repo = {:?}\nhost = {host:?}\n[[source]]\nname = \"docs\"\npath = {:?}\n\
             [[source]]\nname = \"dev\"\npath = {:?}\nexclude = [\"node_modules\"]\n{extra}",
            self.repo(),
            self.path("docs"),
            self.path("dev"),
        );
        fs::write(self.path("config.toml"), text).unwrap();
    }

    pub fn write(&self, relative: &str, content: &str) {
        let path = self.path(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    pub fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.path(relative)).unwrap()
    }

    pub fn exists(&self, relative: &str) -> bool {
        self.path(relative).exists()
    }

    pub fn remove(&self, relative: &str) {
        fs::remove_file(self.path(relative)).unwrap();
    }

    pub fn run(&self, arguments: &[&str]) -> Run {
        self.run_with(&self.path("config.toml"), arguments)
    }

    /// The command line of a run, for tests that need to start it and watch it.
    pub fn command(&self, arguments: &[&str]) -> Command {
        self.command_with(&self.path("config.toml"), arguments)
    }

    fn command_with(&self, config: &Path, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_chronocopy"));
        command
            .arg("--config")
            .arg(config)
            .args(arguments)
            // Nothing a test runs may leave files in the real home folder.
            .env("HOME", self.folder.path());
        command
    }

    pub fn run_with(&self, config: &Path, arguments: &[&str]) -> Run {
        let output = self.command_with(config, arguments).output().unwrap();
        Run {
            code: output.status.code().unwrap_or(-1),
            out: String::from_utf8_lossy(&output.stdout).into_owned(),
            err: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    /// Starts a command without waiting for it, so that a test can kill it.
    pub fn spawn(&self, arguments: &[&str]) -> Child {
        self.command(arguments).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()
    }

    pub fn write_bytes(&self, relative: &str, content: &[u8]) {
        let path = self.path(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// Like `run`, with `--json` in front, which also makes a usage error a document.
    pub fn run_json(&self, arguments: &[&str]) -> Run {
        self.run(&[&["--json"], arguments].concat())
    }

    pub fn to(&self, folder: &str) -> String {
        self.path(folder).display().to_string()
    }

    /// For tests that need to choose "now", which the command line cannot.
    pub fn session(&self) -> Session {
        let config = Config::load(&self.path("config.toml")).unwrap();
        Session::open(config, false, Interrupt::default(), &|_| {}).unwrap()
    }

    /// Number of files below a folder of the repository.
    pub fn count(&self, folder: &str) -> usize {
        fn count(path: &Path) -> usize {
            let Ok(entries) = fs::read_dir(path) else { return 0 };
            entries.map(|entry| entry.unwrap().path()).map(|path| if path.is_dir() { count(&path) } else { 1 }).sum()
        }
        count(&self.repo().join(folder))
    }
}

/// A time of a local day, so that several backups are sure to share the day.
pub fn at(days: u64, hour: u32) -> DateTime<Utc> {
    let day = Local::now().date_naive() - Days::new(days);
    day.and_hms_opt(hour, 0, 0).unwrap().and_local_timezone(Local).unwrap().to_utc()
}

pub fn back_up_at(env: &Env, now: DateTime<Utc>) {
    let options = backup::Options { dry_run: false, rehash: false, strict: false, break_lock: false, now };
    backup::run(&env.session(), options).unwrap();
}

/// What a restore has to bring back: content hash, permission bits, size and whole-second time.
pub type Meta = (String, u32, u64, i64);

/// The files below `folders` of `root`, keyed `folder/relative path`.
pub fn tree(root: &Path, folders: &[&str]) -> BTreeMap<String, Meta> {
    fn visit(base: &Path, path: &Path, found: &mut BTreeMap<String, Meta>) {
        let Ok(entries) = fs::read_dir(path) else { return };
        for entry in entries.map(Result::unwrap) {
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path).unwrap();
            if metadata.is_dir() {
                visit(base, &path, found);
                continue;
            }
            // Links are `extras`.
            if metadata.is_symlink() {
                continue;
            }
            let hash = blake3::hash(&fs::read(&path).unwrap()).to_hex().to_string();
            let key = path.strip_prefix(base).unwrap().display().to_string();
            found.insert(key, (hash, metadata.permissions().mode() & 0o777, metadata.len(), metadata.mtime()));
        }
    }
    let mut found = BTreeMap::new();
    folders.iter().for_each(|folder| visit(root, &root.join(folder), &mut found));
    found
}

/// What a restore has to bring back besides content: links, empty folders and extended attributes.
pub fn extras(root: &Path, folders: &[&str]) -> BTreeMap<String, String> {
    fn attributes(path: &Path) -> String {
        let mut found: Vec<_> = xattr::list(path)
            .unwrap()
            .map(|name| name.into_string().unwrap())
            .filter(|name| is_recorded(name))
            .map(|name| {
                let value = xattr::get(path, &name).unwrap().unwrap();
                format!("{name}={}", blake3::hash(&value).to_hex())
            })
            .collect();
        found.sort();
        found.join(" ")
    }
    fn visit(base: &Path, path: &Path, found: &mut BTreeMap<String, String>) {
        let key = path.strip_prefix(base).unwrap().display().to_string();
        let metadata = fs::symlink_metadata(path).unwrap();
        if metadata.is_symlink() {
            found.insert(key, format!("-> {}", fs::read_link(path).unwrap().display()));
            return;
        }
        let attributes = attributes(path);
        if metadata.is_dir() {
            let entries: Vec<_> = fs::read_dir(path).unwrap().map(|entry| entry.unwrap().path()).collect();
            if entries.is_empty() || !attributes.is_empty() {
                found.insert(format!("{key}/"), attributes);
            }
            entries.iter().for_each(|entry| visit(base, entry, found));
        } else if !attributes.is_empty() {
            found.insert(key, attributes);
        }
    }
    let mut found = BTreeMap::new();
    for folder in folders.iter().filter(|folder| root.join(folder).exists()) {
        for entry in fs::read_dir(root.join(folder)).unwrap() {
            visit(root, &entry.unwrap().path(), &mut found);
        }
    }
    found
}

/// Sets an extended attribute. Its name starts with `user.`, which Linux needs.
pub fn tag(env: &Env, relative: &str, name: &str, value: &[u8]) {
    xattr::set(env.path(relative), format!("user.{name}"), value).unwrap();
}

/// Deterministic, incompressible-looking content: the same seed gives the same bytes.
pub fn noise(seed: u64, length: usize) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..length)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}
