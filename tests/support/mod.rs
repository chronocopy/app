//! A throw-away world: source folders, a "NAS" folder and a config, all in a temporary folder.
#![allow(dead_code)] // each test binary uses its own part

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use chronocopy::{commands::session::Session, infra::config::Config, infra::interrupt::Interrupt};
use serde_json::Value;
use tempfile::TempDir;

pub struct Env {
    folder: TempDir,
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
        let env = Self { folder: tempfile::tempdir().unwrap() };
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
        self.path("nas/repo")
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

    pub fn run_with(&self, config: &Path, arguments: &[&str]) -> Run {
        let output = Command::new(env!("CARGO_BIN_EXE_chronocopy"))
            .arg("--config")
            .arg(config)
            .args(arguments)
            // Nothing a test runs may leave files in the real home folder.
            .env("HOME", self.folder.path())
            .output()
            .unwrap();
        Run {
            code: output.status.code().unwrap_or(-1),
            out: String::from_utf8_lossy(&output.stdout).into_owned(),
            err: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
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
        Session::open(config, false, Interrupt::default()).unwrap()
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
