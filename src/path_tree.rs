use std::collections::BTreeMap;

use rustc_hash::FxHashSet;

/// A row of a file tree: a folder or one of the files given to [`build`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathRow {
    Folder {
        /// The folder's path from the root, which identifies it.
        path: String,
        /// What the row shows: one folder name, or several when single folders are merged.
        label: String,
        depth: usize,
        expanded: bool,
        /// Files below the folder, at any depth.
        files: Vec<usize>,
    },
    File {
        /// Position of the file in the list given to [`build`].
        index: usize,
        label: String,
        depth: usize,
    },
}

#[derive(Default)]
struct Folder {
    folders: BTreeMap<String, Folder>,
    files: Vec<(String, usize)>,
}

impl Folder {
    fn all_files(&self, out: &mut Vec<usize>) {
        for folder in self.folders.values() {
            folder.all_files(out);
        }
        out.extend(self.files.iter().map(|(_, index)| *index));
    }
}

/// Lays out `paths` as a tree: folders first, then files, by name; a folder holding just
/// one folder and nothing else is merged into it, as in `src/app`. Folders in `collapsed`
/// hide what they hold.
pub fn build<'a>(
    paths: impl IntoIterator<Item = &'a str>,
    collapsed: &FxHashSet<String>,
) -> Vec<PathRow> {
    let mut root = Folder::default();
    for (index, path) in paths.into_iter().enumerate() {
        let mut folder = &mut root;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_some() {
                folder = folder.folders.entry(part.to_owned()).or_default();
            } else {
                folder.files.push((part.to_owned(), index));
            }
        }
    }
    let mut rows = Vec::new();
    emit(&root, "", 0, collapsed, &mut rows);
    rows
}

fn emit(
    folder: &Folder,
    prefix: &str,
    depth: usize,
    collapsed: &FxHashSet<String>,
    rows: &mut Vec<PathRow>,
) {
    for (name, mut child) in &folder.folders {
        let mut label = name.clone();
        let mut path = join(prefix, name);
        while child.files.is_empty() && child.folders.len() == 1 {
            let (next_name, next) = child.folders.iter().next().expect("one folder");
            label = format!("{label}/{next_name}");
            path = join(&path, next_name);
            child = next;
        }
        let expanded = !collapsed.contains(&path);
        let mut files = Vec::new();
        child.all_files(&mut files);
        rows.push(PathRow::Folder {
            path: path.clone(),
            label,
            depth,
            expanded,
            files,
        });
        if expanded {
            emit(child, &path, depth + 1, collapsed, rows);
        }
    }
    let mut files = folder.files.clone();
    files.sort();
    for (name, index) in files {
        rows.push(PathRow::File {
            index,
            label: name,
            depth,
        });
    }
}

fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}/{name}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(rows: &[PathRow]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                PathRow::Folder {
                    label,
                    depth,
                    files,
                    ..
                } => {
                    format!("{}{label}/ ({})", "  ".repeat(*depth), files.len())
                }
                PathRow::File {
                    label,
                    depth,
                    index,
                } => format!("{}{label} #{index}", "  ".repeat(*depth)),
            })
            .collect()
    }

    #[test]
    fn merges_single_folders_and_puts_folders_first() {
        let paths = [
            "src/app/channels/page.tsx",
            "src/app/posts/page.tsx",
            "src/app/posts/button.tsx",
            "README.md",
            "src/lib.rs",
        ];
        let rows = build(paths, &FxHashSet::default());
        assert_eq!(
            summary(&rows),
            [
                "src/ (4)",
                "  app/ (3)",
                "    channels/ (1)",
                "      page.tsx #0",
                "    posts/ (2)",
                "      button.tsx #2",
                "      page.tsx #1",
                "  lib.rs #4",
                "README.md #3",
            ]
        );
    }

    #[test]
    fn collapsed_folders_hide_their_files() {
        let paths = ["a/b/c.txt", "a/d.txt"];
        let mut collapsed = FxHashSet::default();
        collapsed.insert("a".to_owned());
        assert_eq!(summary(&build(paths, &collapsed)), ["a/ (2)"]);
    }
}
