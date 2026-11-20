use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context as _, Result};
use vcs::ObjectId;
use vcs::partial::{HunkKey, PartialText};
use vcs::status::{LocalChange, StatusKind};

use crate::i18n::{fill, t};
use crate::project::{Notice, OperationContext};

fn nul_separated(paths: &[String]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for path in paths {
        bytes.extend_from_slice(path.as_bytes());
        bytes.push(0);
    }
    bytes
}

/// Puts tracked files back to their version in `HEAD`, in the index and the working tree.
/// Files new since `HEAD` leave the index, and the working tree too when `delete_added`.
pub fn rollback(
    context: &OperationContext,
    files: Vec<(usize, LocalChange)>,
    delete_added: bool,
) -> Result<Option<Notice>> {
    let count = files.len();
    let mut by_repo: BTreeMap<usize, (Vec<String>, Vec<String>)> = BTreeMap::new();
    for (repo, change) in files {
        let (restore, added) = by_repo.entry(repo).or_default();
        match change.kind {
            StatusKind::Added => added.push(change.path),
            StatusKind::Renamed => {
                restore.extend(change.old_path);
                added.push(change.path);
            }
            StatusKind::Modified | StatusKind::Deleted | StatusKind::Conflicted => {
                restore.push(change.path)
            }
        }
    }
    for (repo, (restore, added)) in by_repo {
        if !restore.is_empty() {
            context.git(repo, |git| {
                git.args([
                    "restore",
                    "--source=HEAD",
                    "--staged",
                    "--worktree",
                    "--pathspec-from-file=-",
                    "--pathspec-file-nul",
                ])
                .stdin(nul_separated(&restore))
            })?;
        }
        if !added.is_empty() {
            context.git(repo, |git| {
                git.args([
                    "rm",
                    "--cached",
                    "-q",
                    "--ignore-unmatch",
                    "--pathspec-from-file=-",
                    "--pathspec-file-nul",
                ])
                .stdin(nul_separated(&added))
            })?;
            if delete_added {
                let root = context.repos[repo].repo.root().to_path_buf();
                let existing: Vec<PathBuf> = added
                    .iter()
                    .map(|path| root.join(path))
                    .filter(|path| path.symlink_metadata().is_ok())
                    .collect();
                if !existing.is_empty() {
                    trash::delete_all(&existing).context("the files can be moved to the Trash")?;
                }
            }
        }
    }
    Ok(Some(Notice::new(fill(
        t().rolled_back,
        &[("count", &count)],
    ))))
}

/// Starts tracking untracked files.
pub fn add_to_git(
    context: &OperationContext,
    files: Vec<(usize, String)>,
) -> Result<Option<Notice>> {
    let count = files.len();
    let mut by_repo: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (repo, path) in files {
        by_repo.entry(repo).or_default().push(path);
    }
    for (repo, paths) in by_repo {
        context.git(repo, |git| {
            git.args(["add", "--pathspec-from-file=-", "--pathspec-file-nul"])
                .stdin(nul_separated(&paths))
        })?;
    }
    Ok(Some(Notice::new(fill(
        t().added_to_git,
        &[("count", &count)],
    ))))
}

/// Moves files of the working trees to the Trash.
pub fn move_to_trash(
    context: &OperationContext,
    files: Vec<(usize, String)>,
) -> Result<Option<Notice>> {
    let paths: Vec<PathBuf> = files
        .iter()
        .map(|(repo, path)| context.repos[*repo].repo.root().join(path))
        .collect();
    trash::delete_all(&paths).context("the files can be moved to the Trash")?;
    Ok(Some(Notice::new(fill(
        t().moved_to_trash,
        &[("count", &paths.len())],
    ))))
}

/// The `.gitignore` line that matches exactly `path` from the top of the working tree.
pub fn ignore_pattern(path: &str) -> String {
    let mut pattern = String::from("/");
    for character in path.trim_end_matches('/').chars() {
        if matches!(character, '*' | '?' | '[' | '\\' | '!' | '#') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    if path.ends_with('/') {
        pattern.push('/');
    }
    pattern
}

/// Adds a line for each of `files` to the `.gitignore` at the top of its repository.
pub fn add_to_gitignore(
    context: &OperationContext,
    files: Vec<(usize, String)>,
) -> Result<Option<Notice>> {
    let mut by_repo: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (repo, path) in files {
        by_repo.entry(repo).or_default().push(path);
    }
    for (repo, paths) in by_repo {
        let file = context.repos[repo].repo.root().join(".gitignore");
        let mut content = match std::fs::read_to_string(&file) {
            Ok(content) => content,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                return Err(error).with_context(|| format!("{} can be read", file.display()));
            }
        };
        if !content.is_empty() && !content.ends_with('\n') {
            content.push('\n');
        }
        for path in &paths {
            content.push_str(&ignore_pattern(path));
            content.push('\n');
        }
        std::fs::write(&file, content)
            .with_context(|| format!("{} can be written", file.display()))?;
    }
    Ok(Some(Notice::new(t().added_to_gitignore)))
}

/// Takes block `hunk` out of the working tree version of `path`, putting back what `HEAD`
/// (`head`, absent for a new file) has there.
pub fn revert_hunk(
    repo: &vcs::Repo,
    path: &str,
    head: Option<ObjectId>,
    hunk: HunkKey,
) -> Result<()> {
    let old = match head {
        Some(id) => vcs::content::blob(&repo.gix(), id)?,
        None => Vec::new(),
    };
    let full = repo.root().join(path);
    let new = std::fs::read(&full).with_context(|| format!("{} can be read", full.display()))?;
    let partial = PartialText::new(&old, &new)
        .with_context(|| format!("{path} is not text that can be changed block by block"))?;
    let chosen: Vec<bool> = partial.keys.iter().map(|key| *key != hunk).collect();
    std::fs::write(&full, partial.apply(&chosen))
        .with_context(|| format!("{} can be written", full.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignore_patterns_match_only_the_given_path() {
        assert_eq!(ignore_pattern("build/out.log"), "/build/out.log");
        assert_eq!(ignore_pattern("dist/"), "/dist/");
        assert_eq!(
            ignore_pattern("notes/#1 [draft]*.md"),
            "/notes/\\#1 \\[draft]\\*.md"
        );
    }
}
