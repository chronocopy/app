//! `config evaluate`: every file the config selects, found by the scan that `backup` and `diff` start from.

use std::path::Path;

use schemars::JsonSchema;
use serde::Serialize;

use super::{Count, backup::FileChange, report};
use crate::{
    domain::types::SourceName,
    infra::{
        config::{Config, Location},
        scan,
    },
};

#[derive(Debug, Serialize, JsonSchema)]
pub struct EvaluatedSource {
    pub name: SourceName,
    pub path: String,
    /// In path order. Empty when the source was skipped.
    pub files: Vec<FileChange>,
    pub total: Count,
    /// Why the source could not be scanned.
    pub skipped: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct EvaluateReport {
    pub sources: Vec<EvaluatedSource>,
    pub total: Count,
    pub warnings: Vec<String>,
}

report!(EvaluateReport => "chronocopy.config-evaluate/1");

pub fn run(config: &Config) -> EvaluateReport {
    // The repository, or its mount point, is never scanned, even inside a source such as `~`.
    let repository: &Path = match &config.location {
        Location::Path(path) => path,
        Location::Smb(smb) => &smb.mount_point,
    };
    let scan = scan::scan(&config.sources, None, &[repository]);
    let sources: Vec<_> = config
        .sources
        .iter()
        .map(|source| {
            let files: Vec<_> = scan
                .files
                .iter()
                .filter(|(key, _)| key.source == source.name)
                .map(|(key, scanned)| FileChange {
                    path: key.path.clone(),
                    size: scanned.size,
                    store: config.large.store_for(&key.path, scanned.size),
                })
                .collect();
            EvaluatedSource {
                name: source.name.clone(),
                path: source.path.display().to_string(),
                total: files.iter().map(|file| file.size).collect(),
                files,
                skipped: scan.skipped.get(&source.name).cloned(),
            }
        })
        .collect();
    EvaluateReport {
        total: sources.iter().flat_map(|source| &source.files).map(|file| file.size).collect(),
        sources,
        warnings: scan.warnings,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::domain::types::Store;

    #[test]
    fn lists_what_the_rules_select_with_totals() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("docs");
        fs::create_dir_all(folder.join("sub")).unwrap();
        fs::write(folder.join("a.txt"), "12345").unwrap();
        fs::write(folder.join("sub/b.txt"), "123").unwrap();
        fs::write(folder.join("big.bin"), "x".repeat(50)).unwrap();
        fs::write(folder.join("skip.log"), "log").unwrap();
        let file = dir.path().join("config.toml");
        let text = format!(
            "repo = '{repo}'\nexclude = ['**/*.log']\n[[source]]\nname = 'docs'\npath = '{docs}'\n\
             [large_files]\ndefault_limit = '10B'\n",
            repo = dir.path().join("repo").display(),
            docs = folder.display(),
        );
        fs::write(&file, text).unwrap();

        let report = run(&Config::load(&file).unwrap());
        let source = &report.sources[0];
        let listed: Vec<_> = source.files.iter().map(|f| (f.path.as_str(), f.size, f.store)).collect();
        assert_eq!(
            listed,
            [("a.txt", 5, Store::Object), ("big.bin", 50, Store::Current), ("sub/b.txt", 3, Store::Object)]
        );
        assert_eq!((source.total.files, source.total.bytes), (3, 58));
        assert_eq!((report.total.files, report.total.bytes), (3, 58));
        assert!(source.skipped.is_none() && report.warnings.is_empty());
    }
}
