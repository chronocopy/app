//! Hands the commit and target to `chronocopy --version`.

use std::{env, path::Path, process::Command};

fn git(arguments: &[&str]) -> Option<String> {
    let output = Command::new("git").args(arguments).output().ok().filter(|output| output.status.success())?;
    String::from_utf8(output.stdout).ok().map(|text| text.trim().to_string()).filter(|text| !text.is_empty())
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    for path in [".git/HEAD", ".git/logs/HEAD"].into_iter().filter(|path| Path::new(path).exists()) {
        println!("cargo:rerun-if-changed={path}");
    }
    let unknown = || "unknown".to_string();
    let values = [
        ("COMMIT", git(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(unknown)),
        ("COMMIT_DATE", git(&["log", "-1", "--format=%cs"]).unwrap_or_else(unknown)),
        ("TARGET", env::var("TARGET").unwrap_or_else(|_| unknown())),
    ];
    for (name, value) in values {
        println!("cargo:rustc-env=CHRONOCOPY_{name}={value}");
    }
}
