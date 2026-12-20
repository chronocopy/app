//! Gitignore-style globs: the config's include/exclude rules and the `<source>/<glob>` selectors.

use anyhow::{Context, Result};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

use super::types::FileKey;

#[derive(Debug, Clone, Default)]
struct Globs {
    files: GlobSet,
    dirs: GlobSet,
}

impl Globs {
    /// `anchor` applies the config rule that a pattern without `/` matches at any depth.
    fn new(patterns: &[String], anchor: bool) -> Result<Self> {
        let (mut files, mut dirs) = (GlobSetBuilder::new(), GlobSetBuilder::new());
        for pattern in patterns {
            let dirs_only = pattern.ends_with('/');
            let body = pattern.trim_end_matches('/');
            let body = match body.strip_prefix('/') {
                Some(rest) => rest.to_string(),
                None if anchor && !body.contains('/') => format!("**/{body}"),
                None => body.to_string(),
            };
            let glob = |text: &str| {
                GlobBuilder::new(text)
                    .literal_separator(true)
                    .build()
                    .with_context(|| format!("invalid pattern {pattern:?}"))
            };
            if !dirs_only {
                files.add(glob(&body)?);
            }
            dirs.add(glob(&body)?);
            // `x/**` also means "do not even enter x".
            if let Some(parent) = body.strip_suffix("/**") {
                dirs.add(glob(parent)?);
            }
        }
        Ok(Self { files: files.build()?, dirs: dirs.build()? })
    }

    /// True if the path or any folder above it matches.
    fn matches_path(&self, path: &str) -> bool {
        self.files.is_match(path) || path.match_indices('/').any(|(i, _)| self.dirs.is_match(&path[..i]))
    }
}

/// The include and exclude rules of one source. Excludes win.
#[derive(Debug, Clone, Default)]
pub struct Rules {
    include: Option<Globs>,
    exclude: Globs,
}

impl Rules {
    pub fn new(include: &[String], exclude: &[String]) -> Result<Self> {
        let include = (!include.is_empty()).then(|| Globs::new(include, true)).transpose()?;
        Ok(Self { include, exclude: Globs::new(exclude, true)? })
    }

    /// Whether the walk should skip this folder entirely. Its parents are already known to be included.
    pub fn prunes(&self, dir: &str) -> bool {
        self.exclude.dirs.is_match(dir)
    }

    pub fn selects(&self, file: &str) -> bool {
        !self.exclude.matches_path(file) && self.include.as_ref().is_none_or(|globs| globs.matches_path(file))
    }
}

/// Picks backed-up files by `<source>/<glob>`. No pattern means everything; a folder means its subtree.
#[derive(Debug, Clone, Default)]
pub struct Selector {
    only: Option<Globs>,
    except: Globs,
}

impl Selector {
    pub fn new(patterns: &[String], excludes: &[String]) -> Result<Self> {
        let only = (!patterns.is_empty()).then(|| Globs::new(patterns, false)).transpose()?;
        Ok(Self { only, except: Globs::new(excludes, false)? })
    }

    pub fn selects(&self, key: &FileKey) -> bool {
        let path = key.to_string();
        !self.except.matches_path(&path) && self.only.as_ref().is_none_or(|globs| globs.matches_path(&path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::{RelPath, SourceName};

    fn strings(patterns: &[&str]) -> Vec<String> {
        patterns.iter().map(|p| p.to_string()).collect()
    }

    fn rules(include: &[&str], exclude: &[&str]) -> Rules {
        Rules::new(&strings(include), &strings(exclude)).unwrap()
    }

    #[test]
    fn slash_less_patterns_match_at_any_depth() {
        let rules = rules(&[], &["node_modules", "*.log"]);
        assert!(rules.prunes("a/b/node_modules"));
        assert!(!rules.selects("a/node_modules/x/y.js"));
        assert!(!rules.selects("deep/down/x.log"));
        assert!(rules.selects("src/main.rs"));
    }

    #[test]
    fn leading_slash_anchors_and_star_stops_at_slash() {
        let rules = rules(&[], &["/build", "docs/*.tmp"]);
        assert!(!rules.selects("build/out"));
        assert!(rules.selects("src/build/out"));
        assert!(!rules.selects("docs/a.tmp"));
        assert!(rules.selects("docs/sub/a.tmp"));
    }

    #[test]
    fn subtree_excludes_prune_the_folder_but_not_a_file_of_that_name() {
        let rules = rules(&[], &["**/target/**", "cache/"]);
        assert!(rules.prunes("x/target"));
        assert!(rules.selects("x/target"));
        assert!(!rules.selects("x/target/debug/a"));
        assert!(rules.selects("cache"));
        assert!(!rules.selects("cache/a"));
    }

    #[test]
    fn excludes_win_over_includes() {
        let rules = rules(&["work", "*.md"], &["work/secret"]);
        assert!(rules.selects("work/a.txt"));
        assert!(rules.selects("other/readme.md"));
        assert!(!rules.selects("other/a.txt"));
        assert!(!rules.selects("work/secret/a.md"));
    }

    #[test]
    fn selectors() {
        let key = |text: &str| {
            let (source, path) = text.split_once('/').unwrap();
            FileKey::new(SourceName::parse(source).unwrap(), RelPath::parse(path).unwrap())
        };
        let picks = |patterns: &[&str], excludes: &[&str], file: &str| {
            Selector::new(&strings(patterns), &strings(excludes)).unwrap().selects(&key(file))
        };
        assert!(picks(&[], &[], "dev/a"));
        assert!(picks(&["docs/**/*.pdf"], &[], "docs/a.pdf"));
        assert!(picks(&["docs/**/*.pdf"], &[], "docs/x/y/a.pdf"));
        assert!(!picks(&["docs/**/*.pdf"], &[], "dev/a.pdf"));
        assert!(picks(&["dev/chronocopy/src"], &[], "dev/chronocopy/src/x/main.rs"));
        assert!(!picks(&["dev/notes.md"], &[], "dev/sub/notes.md"));
        assert!(picks(&["*/**/*.xlsx"], &[], "docs/a.xlsx"));
        assert!(picks(&["docs"], &[], "docs/a.xlsx"));
        assert!(!picks(&["dev"], &["dev/**/target/**"], "dev/a/target/b"));
    }
}
