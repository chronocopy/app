//! The files of one snapshot as folders, shown one level at a time.

use std::collections::{BTreeMap, BTreeSet};

use crate::domain::{manifest::FileEntry, types::Store};

#[derive(Debug, Default)]
struct Node {
    children: BTreeMap<String, Node>,
    /// Modification time and store, if this is a file.
    file: Option<(i64, Store)>,
    bytes: u64,
    files: u64,
}

/// One visible line.
#[derive(Debug, PartialEq, Eq)]
pub struct Row {
    /// `<source>` or `<source>/<path>`, as `Selector::literal` takes it.
    pub path: String,
    pub name: String,
    pub depth: usize,
    /// `Some(open)` for a folder.
    pub folder: Option<bool>,
    pub bytes: u64,
    pub files: u64,
    pub modified: Option<i64>,
    pub current_only: bool,
}

#[derive(Debug, Default)]
pub struct Tree {
    root: Node,
    rows: Vec<Row>,
}

impl Tree {
    pub fn new<'a>(entries: impl IntoIterator<Item = &'a FileEntry>, open: &BTreeSet<String>) -> Self {
        let mut tree = Self::default();
        for entry in entries {
            let mut node = &mut tree.root;
            let parts = std::iter::once(entry.key.source.as_str()).chain(entry.key.path.as_str().split('/'));
            for part in parts {
                if !node.children.contains_key(part) {
                    node.children.insert(part.into(), Node::default());
                }
                let Some(next) = node.children.get_mut(part) else { break };
                node = next;
                node.bytes += entry.size;
                node.files += 1;
            }
            node.file = Some((entry.mtime, entry.store));
        }
        tree.refresh(open);
        tree
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Rebuilds the visible lines after folders were opened or closed.
    pub fn refresh(&mut self, open: &BTreeSet<String>) {
        fn visit(node: &Node, above: &str, depth: usize, open: &BTreeSet<String>, rows: &mut Vec<Row>) {
            // Folders first, then files, each by name.
            let (folders, files): (Vec<_>, Vec<_>) =
                node.children.iter().partition(|(_, child)| !child.children.is_empty());
            for (name, child) in folders.into_iter().chain(files) {
                let path = if above.is_empty() { name.clone() } else { format!("{above}/{name}") };
                let folder = (!child.children.is_empty()).then(|| open.contains(&path));
                rows.push(Row {
                    path: path.clone(),
                    name: name.clone(),
                    depth,
                    folder,
                    bytes: child.bytes,
                    files: child.files,
                    modified: child.file.map(|(modified, _)| modified),
                    current_only: child.file.is_some_and(|(_, store)| store == Store::Current),
                });
                if folder == Some(true) {
                    visit(child, &path, depth + 1, open, rows);
                }
            }
        }
        self.rows.clear();
        visit(&self.root, "", 0, open, &mut self.rows);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::domain::types::{FileKey, RelPath, SourceName};

    pub fn entry(source: &str, path: &str, size: u64) -> FileEntry {
        FileEntry {
            key: FileKey::new(SourceName::parse(source).unwrap(), RelPath::parse(path).unwrap()),
            size,
            mtime: 0,
            mode: None,
            hash: blake3::hash(format!("{path}{size}").as_bytes()).into(),
            store: Store::Object,
            attributes: Default::default(),
            link: None,
        }
    }

    #[test]
    fn folders_come_first_and_add_up_what_is_below_them() {
        let entries = [entry("docs", "b.txt", 1), entry("docs", "z/a.txt", 2), entry("docs", "z/y/c", 4)];
        let mut open = BTreeSet::from(["docs".to_string()]);
        let mut tree = Tree::new(&entries, &open);
        let shown = |tree: &Tree| -> Vec<(String, usize, u64)> {
            tree.rows().iter().map(|row| (row.path.clone(), row.depth, row.bytes)).collect()
        };
        assert_eq!(shown(&tree), [("docs".into(), 0, 7), ("docs/z".into(), 1, 6), ("docs/b.txt".into(), 1, 1)]);

        open.insert("docs/z".into());
        tree.refresh(&open);
        let paths: Vec<_> = tree.rows().iter().map(|row| row.path.as_str()).collect();
        assert_eq!(paths, ["docs", "docs/z", "docs/z/y", "docs/z/a.txt", "docs/b.txt"]);
        assert_eq!(tree.rows()[1].files, 2);
    }
}
