use std::path::Path;

use anyhow::{Context as _, Result, ensure};

use crate::command::{Console, GitCommand, Output, run_checked};
use crate::{ObjectId, Repo};

/// A file to put into a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitFile {
    /// The file as the working tree has it, or its removal when the working tree lacks it.
    /// A renamed file also leaves `old_path`.
    Worktree {
        path: String,
        old_path: Option<String>,
    },
    /// The file's removal, even when the working tree still has it.
    Removal { path: String },
    /// `content` in place of the working tree's version, as when only some changes go in.
    Content {
        path: String,
        old_path: Option<String>,
        content: Vec<u8>,
        executable: bool,
    },
}

impl CommitFile {
    /// Every path the commit changes for this file.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        let (path, old_path) = match self {
            CommitFile::Worktree { path, old_path }
            | CommitFile::Content { path, old_path, .. } => (path.as_str(), old_path.as_deref()),
            CommitFile::Removal { path } => (path.as_str(), None),
        };
        std::iter::once(path).chain(old_path)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitOptions {
    pub message: String,
    /// Replace the last commit instead of adding one.
    pub amend: bool,
    /// Add a `Signed-off-by` line for the committer.
    pub sign_off: bool,
    /// Don't run the `pre-commit` and `commit-msg` hooks.
    pub skip_hooks: bool,
    /// `Name <email>` to record as the author instead of the configured user.
    pub author: Option<String>,
}

fn nul_separated<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<u8> {
    let mut bytes = Vec::new();
    for path in paths {
        bytes.extend_from_slice(path.as_bytes());
        bytes.push(0);
    }
    bytes
}

/// Whether `path` in the working tree should be stored as an executable file.
pub fn worktree_executable(repo: &Repo, path: &str, head_executable: bool) -> Result<bool> {
    let file_mode = repo
        .gix()
        .config_snapshot()
        .boolean("core.fileMode")
        .unwrap_or(true);
    if !file_mode {
        return Ok(head_executable);
    }
    let full = repo.root().join(path);
    let metadata =
        std::fs::metadata(&full).with_context(|| format!("{} can be read", full.display()))?;
    Ok(executable_on_disk(&metadata))
}

#[cfg(unix)]
fn executable_on_disk(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable_on_disk(_: &std::fs::Metadata) -> bool {
    false
}

/// `git commit` with `options`, its message saved in `folder`.
fn commit_command(base: &GitCommand, folder: &Path, options: &CommitOptions) -> Result<GitCommand> {
    let message = folder.join("message");
    std::fs::write(&message, &options.message).context("the commit message can be saved")?;
    let mut command = base.clone().arg("commit").arg("-F").arg(&message);
    if options.amend {
        command = command.arg("--amend");
    }
    if options.sign_off {
        command = command.arg("--signoff");
    }
    if options.skip_hooks {
        command = command.arg("--no-verify");
    }
    if let Some(author) = &options.author {
        command = command.arg(format!("--author={author}"));
    }
    Ok(command)
}

fn head_id(repo: &Repo, console: &Console) -> Result<ObjectId> {
    let head = run_checked(
        &GitCommand::new(repo.root()).args(["rev-parse", "HEAD"]),
        repo.name(),
        console,
    )?;
    ObjectId::from_hex(head.stdout.trim().as_bytes()).context("git names the new commit")
}

/// Commits what the index of `repo` holds, as `git commit` does; with `all_tracked`, every
/// change to a tracked file is staged first.
pub fn commit_index(
    repo: &Repo,
    all_tracked: bool,
    options: &CommitOptions,
    console: &Console,
) -> Result<ObjectId> {
    ensure!(
        !options.message.trim().is_empty(),
        "the commit message is empty"
    );
    let base = GitCommand::new(repo.root());
    if all_tracked {
        run_checked(&base.clone().args(["add", "-u"]), repo.name(), console)?;
    }
    let scratch = tempfile::Builder::new()
        .prefix("paralog-commit-")
        .tempdir_in(repo.git_dir())
        .context("a temporary folder can be made in the repository")?;
    run_checked(
        &commit_command(&base, scratch.path(), options)?,
        repo.name(),
        console,
    )?;
    head_id(repo, console)
}

/// Commits `files` from the working tree of `repo` and nothing else, whatever else the index
/// holds: the commit is built in an index of its own, starting from `HEAD`. Afterwards the
/// real index takes the committed versions of those files. Hooks run as for any commit.
pub fn commit(
    repo: &Repo,
    files: &[CommitFile],
    options: &CommitOptions,
    console: &Console,
) -> Result<ObjectId> {
    ensure!(
        !options.message.trim().is_empty(),
        "the commit message is empty"
    );
    let scratch = tempfile::Builder::new()
        .prefix("paralog-commit-")
        .tempdir_in(repo.git_dir())
        .context("a temporary folder can be made in the repository")?;
    let index = scratch.path().join("index");
    let base = GitCommand::new(repo.root());
    let in_index = |command: GitCommand| -> Result<Output> {
        run_checked(&command.env("GIT_INDEX_FILE", &index), repo.name(), console)
    };

    let born = !repo.gix().head().context("HEAD can be read")?.is_unborn();
    in_index(if born {
        base.clone().args(["read-tree", "HEAD"])
    } else {
        base.clone().args(["read-tree", "--empty"])
    })?;

    let mut removed: Vec<&str> = Vec::new();
    let mut updated: Vec<&str> = Vec::new();
    let mut records: Vec<u8> = Vec::new();
    for file in files {
        match file {
            CommitFile::Worktree { path, old_path } => {
                updated.push(path);
                removed.extend(old_path.as_deref());
            }
            CommitFile::Removal { path } => removed.push(path),
            CommitFile::Content {
                path,
                old_path,
                content,
                executable,
            } => {
                let output = in_index(
                    base.clone()
                        .args(["hash-object", "-w", "--stdin"])
                        .arg(format!("--path={path}"))
                        .stdin(content.clone()),
                )?;
                let id = output.stdout.trim();
                let mode = if *executable { "100755" } else { "100644" };
                records.extend_from_slice(format!("{mode} {id}\t{path}").as_bytes());
                records.push(0);
                removed.extend(old_path.as_deref());
            }
        }
    }
    if !removed.is_empty() {
        in_index(
            base.clone()
                .args(["update-index", "--force-remove", "-z", "--stdin"])
                .stdin(nul_separated(removed.iter().copied())),
        )?;
    }
    if !updated.is_empty() {
        in_index(
            base.clone()
                .args(["update-index", "--add", "--remove", "-z", "--stdin"])
                .stdin(nul_separated(updated.iter().copied())),
        )?;
    }
    if !records.is_empty() {
        in_index(
            base.clone()
                .args(["update-index", "-z", "--index-info"])
                .stdin(records),
        )?;
    }

    in_index(commit_command(&base, scratch.path(), options)?)?;

    let id = head_id(repo, console)?;
    let paths = nul_separated(files.iter().flat_map(CommitFile::paths));
    run_checked(
        &base
            .args([
                "reset",
                "-q",
                "--pathspec-from-file=-",
                "--pathspec-file-nul",
            ])
            .stdin(paths),
        repo.name(),
        console,
    )?;
    Ok(id)
}
