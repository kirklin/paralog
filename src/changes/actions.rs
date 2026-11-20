use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context as _, Result};
use vcs::ObjectId;
use vcs::partial::{HunkKey, PartialText};
use vcs::status::{LocalChange, StatusKind};

use crate::i18n::{fill, t};
use crate::project::{Notice, OperationContext, Report};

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
) -> Result<Report> {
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
    Ok(Notice::new(fill(t().rolled_back, &[("count", &count)])).into())
}

/// Starts tracking untracked files.
pub fn add_to_git(context: &OperationContext, files: Vec<(usize, String)>) -> Result<Report> {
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
    Ok(Notice::new(fill(t().added_to_git, &[("count", &count)])).into())
}

fn by_repo(files: Vec<(usize, String)>) -> BTreeMap<usize, Vec<String>> {
    let mut grouped: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (repo, path) in files {
        grouped.entry(repo).or_default().push(path);
    }
    grouped
}

/// Puts the working tree versions of `files` into the index, removals included; untracked
/// files start being tracked.
pub fn stage(context: &OperationContext, files: Vec<(usize, String)>) -> Result<Report> {
    let count = files.len();
    for (repo, paths) in by_repo(files) {
        context.git(repo, |git| {
            git.args([
                "add",
                "--ignore-errors",
                "-A",
                "--pathspec-from-file=-",
                "--pathspec-file-nul",
            ])
            .stdin(nul_separated(&paths))
        })?;
    }
    Ok(Notice::new(fill(t().staged_files, &[("count", &count)])).into())
}

/// Starts tracking untracked `files` with nothing of them staged yet.
pub fn stage_without_content(
    context: &OperationContext,
    files: Vec<(usize, String)>,
) -> Result<Report> {
    let count = files.len();
    for (repo, paths) in by_repo(files) {
        context.git(repo, |git| {
            git.args([
                "add",
                "--intent-to-add",
                "--pathspec-from-file=-",
                "--pathspec-file-nul",
            ])
            .stdin(nul_separated(&paths))
        })?;
    }
    Ok(Notice::new(fill(t().staged_files, &[("count", &count)])).into())
}

/// Puts the `HEAD` versions of `files` back into the index, leaving the working tree alone.
pub fn unstage(context: &OperationContext, files: Vec<(usize, String)>) -> Result<Report> {
    let count = files.len();
    for (repo, paths) in by_repo(files) {
        let born = context.repos[repo]
            .repo
            .gix()
            .head()
            .context("HEAD can be read")?
            .id()
            .is_some();
        context.git(repo, |git| {
            let git = if born {
                git.args(["reset", "-q"])
            } else {
                git.args(["rm", "--cached", "-q", "-r", "--ignore-unmatch"])
            };
            git.args(["--pathspec-from-file=-", "--pathspec-file-nul"])
                .stdin(nul_separated(&paths))
        })?;
    }
    Ok(Notice::new(fill(t().unstaged_files, &[("count", &count)])).into())
}

/// Puts the index versions of `files` back into the working tree, dropping what isn't
/// staged.
pub fn rollback_unstaged(
    context: &OperationContext,
    files: Vec<(usize, String)>,
) -> Result<Report> {
    let count = files.len();
    for (repo, paths) in by_repo(files) {
        context.git(repo, |git| {
            git.args(["checkout", "--pathspec-from-file=-", "--pathspec-file-nul"])
                .stdin(nul_separated(&paths))
        })?;
    }
    Ok(Notice::new(fill(t().rolled_back, &[("count", &count)])).into())
}

/// Writes `content` as the index version of `path`, keeping its mode, or `executable` for a
/// file the index lacks.
pub fn write_index_version(
    context: &OperationContext,
    repo: usize,
    path: &str,
    content: Vec<u8>,
    executable: bool,
) -> Result<()> {
    let output = context.git(repo, |git| {
        git.args(["hash-object", "-w", "--stdin"])
            .arg(format!("--path={path}"))
            .stdin(content)
    })?;
    let id = output.stdout.trim().to_owned();
    let mode = if executable { "100755" } else { "100644" };
    let mut record = format!("{mode} {id}\t{path}").into_bytes();
    record.push(0);
    context.git(repo, |git| {
        git.args(["update-index", "--add", "-z", "--index-info"])
            .stdin(record)
    })?;
    Ok(())
}

/// Stages block `hunk` of the unstaged change to `path`: the index takes it from the working
/// tree, keeping the rest of what it holds.
pub fn stage_hunk(
    context: &OperationContext,
    repo: usize,
    path: &str,
    hunk: HunkKey,
) -> Result<Report> {
    let state = &context.repos[repo];
    let gix = state.repo.gix();
    let index = vcs::content::index_version(&gix, path)?;
    let old = match index {
        Some(version) => vcs::content::blob(&gix, version.id)?,
        None => Vec::new(),
    };
    let new = vcs::content::worktree_file(state.repo.root(), path)?.unwrap_or_default();
    let partial = PartialText::new(&old, &new)
        .with_context(|| format!("{path} is not text that can be staged block by block"))?;
    let chosen: Vec<bool> = partial.keys.iter().map(|key| *key == hunk).collect();
    let executable = vcs::commit::worktree_executable(
        &state.repo,
        path,
        index.is_some_and(|version| version.mode == vcs::changes::FileMode::Executable),
    )?;
    write_index_version(context, repo, path, partial.apply(&chosen), executable)?;
    Ok(Report::default())
}

/// Unstages block `hunk` of the staged change to `path`: the index puts back what `HEAD` has
/// there and keeps its other changes.
pub fn unstage_hunk(
    context: &OperationContext,
    repo: usize,
    path: &str,
    hunk: HunkKey,
) -> Result<Report> {
    let gix = context.repos[repo].repo.gix();
    let index = vcs::content::index_version(&gix, path)?
        .with_context(|| format!("the index holds {path}"))?;
    let old = match vcs::content::head_blob(&gix, path)? {
        Some(id) => vcs::content::blob(&gix, id)?,
        None => Vec::new(),
    };
    let new = vcs::content::blob(&gix, index.id)?;
    let partial = PartialText::new(&old, &new)
        .with_context(|| format!("{path} is not text that can be unstaged block by block"))?;
    let chosen: Vec<bool> = partial.keys.iter().map(|key| *key != hunk).collect();
    let executable = index.mode == vcs::changes::FileMode::Executable;
    write_index_version(context, repo, path, partial.apply(&chosen), executable)?;
    Ok(Report::default())
}

/// Moves files of the working trees to the Trash.
pub fn move_to_trash(context: &OperationContext, files: Vec<(usize, String)>) -> Result<Report> {
    let paths: Vec<PathBuf> = files
        .iter()
        .map(|(repo, path)| context.repos[*repo].repo.root().join(path))
        .collect();
    trash::delete_all(&paths).context("the files can be moved to the Trash")?;
    Ok(Notice::new(fill(t().moved_to_trash, &[("count", &paths.len())])).into())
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
pub fn add_to_gitignore(context: &OperationContext, files: Vec<(usize, String)>) -> Result<Report> {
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
    Ok(Notice::new(t().added_to_gitignore).into())
}

/// Takes block `hunk` out of the working tree version of `path`, putting back what `base`
/// (the version in `HEAD` or the index, absent for a new file) has there.
pub fn revert_hunk(
    repo: &vcs::Repo,
    path: &str,
    base: Option<ObjectId>,
    hunk: HunkKey,
) -> Result<()> {
    let old = match base {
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
