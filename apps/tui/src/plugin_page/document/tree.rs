//! A file tree's folders and files as rows, each at its depth.
use std::collections::BTreeMap;
use vendetta_kit::diffs::TreeFile;

/// A folder, or one of its files, at its depth.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TreeRow {
    Folder {
        name: String,
        depth: usize,
    },
    File {
        name: String,
        depth: usize,
        /// Its place among the tree's files.
        index: usize,
    },
}

#[derive(Default)]
struct Folder {
    folders: BTreeMap<String, Folder>,
    files: Vec<(String, usize)>,
}

/// Folders folded to their common path (`src/kit` rather than `src`, then
/// `kit`), sorted, then their files in order, each at its depth.
pub(super) fn tree_rows(files: &[TreeFile]) -> Vec<TreeRow> {
    let mut root = Folder::default();
    for (index, file) in files.iter().enumerate() {
        let parts: Vec<&str> = file
            .path
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        let mut at = &mut root;
        for part in parts.iter().take(parts.len().saturating_sub(1)) {
            at = at.folders.entry((*part).to_owned()).or_default();
        }
        let name = parts.last().map_or(file.path.as_str(), |name| name);
        at.files.push((name.to_owned(), index));
    }
    let mut rows = Vec::new();
    walk(&root, 0, &mut rows);
    rows
}

fn walk(folder: &Folder, depth: usize, rows: &mut Vec<TreeRow>) {
    for (name, child) in &folder.folders {
        let mut label = name.clone();
        let mut inner = child;
        while inner.files.is_empty()
            && inner.folders.len() == 1
            && let Some((more, next)) = inner.folders.iter().next()
        {
            label = format!("{label}/{more}");
            inner = next;
        }
        rows.push(TreeRow::Folder { name: label, depth });
        walk(inner, depth + 1, rows);
    }
    for (name, index) in &folder.files {
        rows.push(TreeRow::File {
            name: name.clone(),
            depth,
            index: *index,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use vendetta_kit::diffs::tree_files;

    #[test]
    fn lone_folders_fold_and_files_list_under_theirs() {
        let files = tree_files(&json!([
            {"path": "src/kit/a.rs"},
            {"path": "src/kit/b.rs"},
            {"path": "README.md"},
        ]));
        let folder = |name: &str, depth| TreeRow::Folder {
            name: name.into(),
            depth,
        };
        let file = |name: &str, depth, index| TreeRow::File {
            name: name.into(),
            depth,
            index,
        };
        assert_eq!(
            tree_rows(&files),
            [
                folder("src/kit", 0),
                file("a.rs", 1, 0),
                file("b.rs", 1, 1),
                file("README.md", 0, 2),
            ]
        );
    }
}
