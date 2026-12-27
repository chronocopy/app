//! Gitignore-style globs: the config's include/exclude rules, the `.gitignore` files of a source and
//! the `<source>/<glob>` selectors.

use std::{borrow::Cow, collections::BTreeMap};

use anyhow::{Context, Result};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use unicode_normalization::{UnicodeNormalization, is_nfc};

use super::{
    failure::{Code, Failure},
    types::FileKey,
};

/// Patterns and names are matched in their composed form: macOS keeps an accented name as it was made,
/// often decomposed, while what is typed is composed, and the two look the same.
fn composed(text: &str) -> Cow<'_, str> {
    if is_nfc(text) { text.into() } else { text.nfc().collect::<String>().into() }
}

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
            let pattern = composed(pattern);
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

    /// No pattern, so nothing matches and no name needs looking at.
    fn is_empty(&self) -> bool {
        self.dirs.is_empty()
    }

    /// True if the path or any folder above it matches.
    fn matches_path(&self, path: &str) -> bool {
        if self.is_empty() {
            return false;
        }
        let path = composed(path);
        self.files.is_match(&*path) || parents(&path).any(|parent| self.dirs.is_match(parent))
    }

    /// True if the folder itself matches.
    fn is_dir_match(&self, dir: &str) -> bool {
        !self.is_empty() && self.dirs.is_match(&*composed(dir))
    }

    /// True if the folder or any folder above it matches.
    fn matches_dir(&self, dir: &str) -> bool {
        if self.is_empty() {
            return false;
        }
        let dir = composed(dir);
        self.dirs.is_match(&*dir) || parents(&dir).any(|parent| self.dirs.is_match(parent))
    }
}

/// The folders above a relative path, outermost first.
pub fn parents(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(|(i, _)| &path[..i])
}

/// Whether `path` is `folder` or lies below it, both written with `/`.
pub fn at_or_below(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The `.gitignore` files of one source, by the folder that holds each; `""` is the source itself.
#[derive(Debug, Default)]
pub struct Ignores(BTreeMap<String, Gitignore>);

impl Ignores {
    /// Adds the `.gitignore` of `folder`. Returns what is wrong with the lines that were left out.
    pub fn add(&mut self, folder: &str, text: &str) -> Vec<String> {
        let mut builder = GitignoreBuilder::new("");
        let mut errors = Vec::new();
        for (number, line) in composed(text.trim_start_matches('\u{feff}')).lines().enumerate() {
            if let Err(error) = builder.add_line(None, line) {
                errors.push(format!("line {}: {error}", number + 1));
            }
        }
        match builder.build() {
            Ok(matcher) => {
                self.0.insert(composed(folder).into_owned(), matcher);
            }
            Err(error) => errors.push(error.to_string()),
        }
        errors
    }

    /// Whether this entry is ignored, not looking at its parents. The deepest file that says
    /// anything about it wins.
    fn matches(&self, path: &str, is_dir: bool) -> bool {
        let path = &*composed(path);
        path.rmatch_indices('/')
            .map(|(i, _)| (&path[..i], &path[i + 1..]))
            .chain([("", path)])
            .find_map(|(folder, rest)| {
                let found = self.0.get(folder)?.matched(rest, is_dir);
                (!found.is_none()).then(|| found.is_ignore())
            })
            .unwrap_or_default()
    }
}

/// What one source backs up. Excludes win over everything.
#[derive(Debug, Clone, Default)]
pub struct Rules {
    include: Option<Globs>,
    exclude: Globs,
    /// `None` if `.gitignore` files are not obeyed, else what is kept although they ignore it.
    keep: Option<Globs>,
}

impl Rules {
    /// `gitignore` is the keep list of a source that obeys `.gitignore` files.
    pub fn new(include: &[String], exclude: &[String], gitignore: Option<&[String]>) -> Result<Self> {
        let include = (!include.is_empty()).then(|| Globs::new(include, true)).transpose()?;
        let keep = gitignore.map(|keep| Globs::new(keep, true)).transpose()?;
        Ok(Self { include, exclude: Globs::new(exclude, true)?, keep })
    }

    pub fn reads_gitignore(&self) -> bool {
        self.keep.is_some()
    }

    /// Whether the walk should skip this folder entirely. Its parents are already known to be included.
    pub fn prunes(&self, dir: &str, ignores: &Ignores) -> bool {
        self.exclude.is_dir_match(dir) || self.ignored(dir, true, ignores)
    }

    /// Whether a folder is recorded for its own sake, when it is empty or has attributes.
    pub fn selects_folder(&self, dir: &str, ignores: &Ignores) -> bool {
        !self.exclude.matches_dir(dir)
            && self.include.as_ref().is_none_or(|globs| globs.matches_dir(dir))
            && !parents(dir).chain([dir]).any(|folder| self.ignored(folder, true, ignores))
    }

    pub fn selects(&self, file: &str, ignores: &Ignores) -> bool {
        !self.exclude.matches_path(file)
            && self.include.as_ref().is_none_or(|globs| globs.matches_path(file))
            && !parents(file).any(|dir| self.ignored(dir, true, ignores))
            && !self.ignored(file, false, ignores)
    }

    /// Ignored by a `.gitignore` and not kept, not looking at whether its parents are.
    fn ignored(&self, path: &str, is_dir: bool, ignores: &Ignores) -> bool {
        self.keep.as_ref().is_some_and(|keep| {
            let kept = if is_dir { keep.matches_dir(path) } else { keep.matches_path(path) };
            !kept && ignores.matches(path, is_dir)
        })
    }
}

/// What a typed pattern stands for. An absolute or `~/` path is that path in every source that holds it
/// or lies below it; anything else is a `<source>/<glob>` already. `sources` are names and folders.
fn located(pattern: &str, sources: &[(&str, &str)], home: &str) -> Result<Vec<String>> {
    let tilde = pattern == "~" || pattern.starts_with("~/");
    let path = if tilde { Cow::Owned(format!("{home}{}", &pattern[1..])) } else { Cow::Borrowed(pattern) };
    if !path.starts_with('/') {
        return Ok(vec![pattern.into()]);
    }
    let path = composed(path.trim_end_matches('/'));
    let below =
        |path: &str, folder: &str| path.strip_prefix(folder).and_then(|rest| rest.strip_prefix('/')).map(String::from);
    let found: Vec<_> = sources
        .iter()
        .filter_map(|(name, folder)| {
            let folder = composed(folder.trim_end_matches('/'));
            if at_or_below(&folder, &path) {
                return Some(name.to_string());
            }
            below(&path, &folder).map(|rest| format!("{name}/{rest}"))
        })
        .collect();
    if !found.is_empty() {
        return Ok(found);
    }
    let home = composed(home);
    if tilde || below(&path, &home).is_some() {
        let folders: Vec<_> = sources.iter().map(|(name, folder)| format!("{name} is {folder}")).collect();
        let message = format!("{pattern} is not inside a backed-up folder");
        let hint = format!("Name a path inside one of these, or use <source>/<glob>: {}.", folders.join(", "));
        return Err(Failure::new(Code::Usage, message, hint).into());
    }
    // `/docs/x` also means the folder `x` of the source `docs`.
    Ok(vec![pattern.into()])
}

/// Picks backed-up files by `<source>/<glob>`. No pattern means everything; a folder means its subtree.
#[derive(Debug, Clone, Default)]
pub struct Selector {
    only: Option<Only>,
    except: Globs,
}

#[derive(Debug, Clone)]
enum Only {
    /// Each pattern as it was typed, with what it matches.
    Globs(Vec<(String, Globs)>),
    /// A source, folder or file by its exact name.
    Literal(String),
}

impl Selector {
    pub fn new(patterns: &[String], excludes: &[String]) -> Result<Self> {
        Self::within(patterns, excludes, &[], "")
    }

    /// Like `new`, and a pattern or exclude may also be a real path inside one of the `sources`.
    pub fn within(patterns: &[String], excludes: &[String], sources: &[(&str, &str)], home: &str) -> Result<Self> {
        let meant = |pattern: &String| match sources {
            [] => Ok(vec![pattern.clone()]),
            _ => located(pattern, sources, home),
        };
        let only = patterns
            .iter()
            .map(|pattern| Ok((pattern.clone(), Globs::new(&meant(pattern)?, false)?)))
            .collect::<Result<Vec<_>>>()?;
        let except = excludes.iter().map(meant).collect::<Result<Vec<_>>>()?.concat();
        Ok(Self { only: (!only.is_empty()).then_some(Only::Globs(only)), except: Globs::new(&except, false)? })
    }

    /// `path` as `<source>` or `<source>/<path>`, in which no character is a wildcard.
    pub fn literal(path: &str) -> Self {
        Self { only: Some(Only::Literal(path.into())), except: Globs::default() }
    }

    pub fn selects(&self, key: &FileKey) -> bool {
        match &self.only {
            // Compared part by part and without allocating: the terminal window asks often.
            Some(Only::Literal(path)) => {
                let (source, below) = path.split_once('/').map_or((path.as_str(), None), |(s, p)| (s, Some(p)));
                key.source.as_str() == source && below.is_none_or(|below| at_or_below(key.path.as_str(), below))
            }
            // Asked for every file of every snapshot, so no name is built when there is nothing to match.
            None if self.except.is_empty() => true,
            only => {
                let path = key.to_string();
                !self.except.matches_path(&path)
                    && only.as_ref().is_none_or(|only| match only {
                        Only::Globs(patterns) => patterns.iter().any(|(_, globs)| globs.matches_path(&path)),
                        Only::Literal(_) => false,
                    })
            }
        }
    }

    /// A warning for each pattern that matches none of `keys`, so that a mistyped one does not go unnoticed
    /// beside another that works. Excludes are not looked at.
    pub fn unmatched<'a>(&self, keys: impl IntoIterator<Item = &'a FileKey>) -> Vec<String> {
        let Some(Only::Globs(patterns)) = &self.only else { return Vec::new() };
        let mut left: Vec<_> = patterns.iter().collect();
        for key in keys {
            if left.is_empty() {
                break;
            }
            let path = key.to_string();
            left.retain(|(_, globs)| !globs.matches_path(&path));
        }
        left.into_iter().map(|(typed, _)| format!("no file matches {typed}")).collect()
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
        Rules::new(&strings(include), &strings(exclude), None).unwrap()
    }

    fn obeying(keep: &[&str], exclude: &[&str]) -> Rules {
        Rules::new(&[], &strings(exclude), Some(&strings(keep))).unwrap()
    }

    fn ignores(files: &[(&str, &str)]) -> Ignores {
        let mut ignores = Ignores::default();
        for (folder, text) in files {
            assert!(ignores.add(folder, text).is_empty());
        }
        ignores
    }

    #[test]
    fn slash_less_patterns_match_at_any_depth() {
        let rules = rules(&[], &["node_modules", "*.log"]);
        assert!(rules.prunes("a/b/node_modules", &Ignores::default()));
        assert!(!rules.selects("a/node_modules/x/y.js", &Ignores::default()));
        assert!(!rules.selects("deep/down/x.log", &Ignores::default()));
        assert!(rules.selects("src/main.rs", &Ignores::default()));
    }

    #[test]
    fn leading_slash_anchors_and_star_stops_at_slash() {
        let rules = rules(&[], &["/build", "docs/*.tmp"]);
        assert!(!rules.selects("build/out", &Ignores::default()));
        assert!(rules.selects("src/build/out", &Ignores::default()));
        assert!(!rules.selects("docs/a.tmp", &Ignores::default()));
        assert!(rules.selects("docs/sub/a.tmp", &Ignores::default()));
    }

    #[test]
    fn subtree_excludes_prune_the_folder_but_not_a_file_of_that_name() {
        let rules = rules(&[], &["**/target/**", "cache/"]);
        assert!(rules.prunes("x/target", &Ignores::default()));
        assert!(rules.selects("x/target", &Ignores::default()));
        assert!(!rules.selects("x/target/debug/a", &Ignores::default()));
        assert!(rules.selects("cache", &Ignores::default()));
        assert!(!rules.selects("cache/a", &Ignores::default()));
    }

    #[test]
    fn excludes_win_over_includes() {
        let rules = rules(&["work", "*.md"], &["work/secret"]);
        assert!(rules.selects("work/a.txt", &Ignores::default()));
        assert!(rules.selects("other/readme.md", &Ignores::default()));
        assert!(!rules.selects("other/a.txt", &Ignores::default()));
        assert!(!rules.selects("work/secret/a.md", &Ignores::default()));
    }

    #[test]
    fn gitignore_files_apply_below_their_folder_and_deeper_ones_win() {
        let found =
            ignores(&[("", "\u{feff}# comment\r\n*.log\r\ntarget/\n/only-top\n"), ("app", "!keep.log\n/dist\n")]);
        let rules = obeying(&[], &[]);
        let picks = |file| rules.selects(file, &found);
        assert!(!picks("a.log") && !picks("app/x/a.log"));
        assert!(picks("app/keep.log") && picks("app/x/keep.log") && !picks("keep.log"));
        assert!(!picks("app/target/a") && picks("target"), "a trailing slash means folders only");
        assert!(!picks("only-top") && picks("app/only-top"));
        assert!(!picks("app/dist/a") && picks("dist/a") && picks("app/x/dist/a"));
        assert!(rules.prunes("app/target", &found) && !rules.prunes("app", &found));
        // Switched off, the same files change nothing.
        assert!(Rules::default().selects("a.log", &found));
    }

    #[test]
    fn nothing_inside_an_ignored_folder_comes_back() {
        let found = ignores(&[("", "out/\n!out/a\n"), ("out", "!b\n")]);
        let rules = obeying(&[], &[]);
        assert!(!rules.selects("out/a", &found));
        assert!(!rules.selects("out/b", &found));
    }

    #[test]
    fn keep_beats_gitignore_and_exclude_beats_keep() {
        let found = ignores(&[("", ".env*\nsecrets/\ndist/\n*.key\n")]);
        let rules = obeying(&[".env*", "secrets/"], &[".env.test"]);
        assert!(rules.selects(".env", &found) && rules.selects("app/.env.local", &found));
        assert!(!rules.selects(".env.test", &found));
        assert!(!rules.prunes("secrets", &found));
        assert!(rules.selects("secrets/deep/a.key", &found));
        // A folder that is ignored is not searched for files to keep.
        assert!(!rules.selects("dist/.env", &found));
        assert!(!rules.selects("a.key", &found));
    }

    #[test]
    fn a_bad_gitignore_line_is_reported_and_the_rest_applies() {
        let mut found = Ignores::default();
        let errors = found.add("", "a{b\n*.log\n");
        assert!(errors.len() == 1 && errors[0].starts_with("line 1:"), "{errors:?}");
        assert!(!obeying(&[], &[]).selects("x.log", &found));
        assert!(obeying(&[], &[]).selects("a{b", &found));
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

    #[test]
    fn a_literal_selector_takes_names_as_they_are() {
        use super::super::types::{RelPath, SourceName};

        let key = |path: &str| FileKey::new(SourceName::parse("docs").unwrap(), RelPath::parse(path).unwrap());
        let folder = Selector::literal("docs/a [1]*");
        assert!(folder.selects(&key("a [1]*")));
        assert!(folder.selects(&key("a [1]*/b.txt")));
        assert!(!folder.selects(&key("a [1]*x")));
        assert!(!folder.selects(&key("a 1x")));
        assert!(Selector::literal("docs").selects(&key("anything")));
        assert!(!Selector::literal("doc").selects(&key("anything")));
        assert!(Selector::literal("docs/a\\b").selects(&key("a\\b")));
    }

    fn key(text: &str) -> FileKey {
        let (source, path) = text.split_once('/').unwrap();
        FileKey::new(SourceName::parse(source).unwrap(), RelPath::parse(path).unwrap())
    }

    #[test]
    fn accented_names_match_in_either_spelling() {
        let (composed, decomposed) = ("M\u{171}szaki", "Mu\u{30b}szaki");
        for (typed, stored) in [(composed, decomposed), (decomposed, composed)] {
            let file = format!("docs/{stored}/{stored}.txt");
            for pattern in [format!("docs/{typed}"), format!("docs/**/*{typed}*")] {
                assert!(Selector::new(std::slice::from_ref(&pattern), &[]).unwrap().selects(&key(&file)), "{pattern}");
            }
            assert!(!Selector::new(&[], &[format!("docs/{typed}")]).unwrap().selects(&key(&file)));
            let excluding = rules(&[], &[typed]);
            assert!(excluding.prunes(stored, &Ignores::default()));
            assert!(!excluding.selects(&format!("{stored}/a"), &Ignores::default()));
            let found = ignores(&[("", &format!("{typed}/\n")), (stored, "*.tmp\n")]);
            assert!(!obeying(&[], &[]).selects(&format!("{stored}/a"), &found));
        }
    }

    #[test]
    fn real_paths_stand_for_the_sources_that_hold_them() {
        let sources = [("home", "/Users/me"), ("dev", "/Users/me/Development"), ("usb", "/Volumes/usb/")];
        let found = |pattern| located(pattern, &sources, "/Users/me").unwrap();
        assert_eq!(found("~/.zshrc"), ["home/.zshrc"]);
        assert_eq!(found("/Users/me/Development/a/"), ["home/Development/a", "dev/a"]);
        assert_eq!(found("~"), ["home", "dev"]);
        assert_eq!(found("/Volumes/usb/x/*.pdf"), ["usb/x/*.pdf"]);
        assert_eq!(found("/Volumes"), ["usb"]);
        for unchanged in ["dev/a", "**/*.pdf", "/dev/a", "~1"] {
            assert_eq!(found(unchanged), [unchanged]);
        }
        let only_dev = [("dev", "/Users/me/Development")];
        assert!(located("~/Downloads/a", &only_dev, "/Users/me").is_err());
        assert!(located("/Users/me/Downloads/a", &only_dev, "/Users/me").is_err());
    }

    #[test]
    fn a_pattern_that_matches_nothing_is_named_as_typed() {
        let sources = [("home", "/Users/me"), ("dev", "/Users/me/Development")];
        let patterns = strings(&["~/Development/a", "dev/nothing"]);
        let selector = Selector::within(&patterns, &[], &sources, "/Users/me").unwrap();
        // `home/Development/a` matches nothing, but what was typed does.
        assert_eq!(selector.unmatched([&key("dev/a")]), ["no file matches dev/nothing"]);
        assert!(Selector::default().unmatched([&key("dev/a")]).is_empty());
    }
}
