//! `config evaluate`: every file the config selects, found by the scan that `backup` and `diff` start from.

use std::{collections::BTreeMap, path::Path};

use schemars::JsonSchema;
use serde::Serialize;

use super::{Count, backup::FileChange, report};
use crate::{
    domain::{
        pattern::parents,
        types::{RelPath, SourceName},
    },
    infra::{
        config::{Config, Location},
        scan,
    },
};

/// A folder and the files counted in it, in place of those files.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EvaluatedFolder {
    /// Below the source; `null` is the source itself.
    pub path: Option<RelPath>,
    /// Only the files directly in the folder are counted: it is above the level, so its subfolders have
    /// entries of their own.
    pub direct_only: bool,
    #[serde(flatten)]
    pub total: Count,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct EvaluatedSource {
    pub name: SourceName,
    pub path: String,
    /// In path order. Empty when the source was skipped, or with `--level`.
    pub files: Vec<FileChange>,
    /// Only with `--level`: in path order, the source itself last. Empty at level 0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folders: Option<Vec<EvaluatedFolder>>,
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

/// `level` adds the files up by folder, that many folders deep, instead of listing them.
pub fn run(config: &Config, level: Option<usize>) -> EvaluateReport {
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
            let total = files.iter().map(|file| file.size).collect();
            let (files, folders) = match level {
                Some(level) => (Vec::new(), Some(collapse(&files, level))),
                None => (files, None),
            };
            EvaluatedSource {
                name: source.name.clone(),
                path: source.path.display().to_string(),
                total,
                files,
                folders,
                skipped: scan.skipped.get(&source.name).cloned(),
            }
        })
        .collect();
    EvaluateReport { total: scan.files.values().map(|file| file.size).collect(), sources, warnings: scan.warnings }
}

/// Every file is counted once, so the entries add up to the source total.
fn collapse(files: &[FileChange], level: usize) -> Vec<EvaluatedFolder> {
    if level == 0 {
        return Vec::new();
    }
    let mut counts = BTreeMap::<(Option<RelPath>, bool), Count>::new();
    for file in files {
        let direct_only = parents(file.path.as_str()).count() < level;
        counts.entry((file.path.folder(level), direct_only)).or_default().add(file.size);
    }
    let mut folders: Vec<_> =
        counts.into_iter().map(|((path, direct_only), total)| EvaluatedFolder { path, direct_only, total }).collect();
    folders.sort_by_key(|folder| folder.path.is_none());
    folders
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

        let config = Config::load(&file).unwrap();
        let report = run(&config, None);
        let source = &report.sources[0];
        let listed: Vec<_> = source.files.iter().map(|f| (f.path.as_str(), f.size, f.store)).collect();
        assert_eq!(
            listed,
            [("a.txt", 5, Store::Object), ("big.bin", 50, Store::Current), ("sub/b.txt", 3, Store::Object)]
        );
        assert_eq!((source.total.files, source.total.bytes), (3, 58));
        assert_eq!((report.total.files, report.total.bytes), (3, 58));
        assert!(source.skipped.is_none() && source.folders.is_none() && report.warnings.is_empty());

        fs::create_dir_all(folder.join("sub/deep")).unwrap();
        fs::write(folder.join("sub/deep/c.txt"), "12").unwrap();
        let collapsed = |level| -> Vec<(Option<String>, bool, u64, u64)> {
            let report = run(&config, Some(level));
            let source = &report.sources[0];
            assert!(source.files.is_empty());
            assert_eq!((source.total.files, source.total.bytes), (4, 60));
            assert_eq!((report.total.files, report.total.bytes), (4, 60));
            let folders = source.folders.as_ref().unwrap();
            folders
                .iter()
                .map(|f| (f.path.clone().map(String::from), f.direct_only, f.total.files, f.total.bytes))
                .collect()
        };
        let sub = |path: &str| Some(path.to_owned());
        assert_eq!(collapsed(0), []);
        assert_eq!(collapsed(1), [(sub("sub"), false, 2, 5), (None, true, 2, 55)]);
        assert_eq!(collapsed(2), [(sub("sub"), true, 1, 3), (sub("sub/deep"), false, 1, 2), (None, true, 2, 55)]);
    }
}
