use std::sync::Arc;

use anyhow::{Context as _, Result};
use vcs::command::{Console, GitCommand, run_checked};

use crate::settings::CommitSettings;

/// A file a commit takes, as the checks before committing look at it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedFile {
    pub repo: usize,
    pub path: String,
    /// Whether the commit removes the file.
    pub deleted: bool,
    /// Whether the file is new to the repository or got another name.
    pub new_name: bool,
}

/// Something about a commit that the user is asked about before it is made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitProblem {
    /// Files with CRLF line separators that Git keeps as they are, as `core.autocrlf` is not
    /// set; fixing sets it for every repository of the user.
    Crlf { files: Vec<String>, repo: usize },
    /// Repository `repo` has no branch checked out.
    DetachedHead { repo: String },
    /// Repository `repo` is in the middle of a rebase that doesn't stop to be edited.
    Rebasing { repo: String },
    /// Files larger than the limit, `bytes` together.
    LargeFiles { count: usize, bytes: u64 },
    /// A file or folder named as Windows reserves.
    ReservedName { name: String },
    /// A file or folder name with characters Windows doesn't allow.
    InvalidCharacters { name: String },
}

/// The value of `core.autocrlf` that fixes CRLF line separators on this system.
pub fn recommended_autocrlf() -> &'static str {
    if cfg!(windows) { "true" } else { "input" }
}

/// The names Windows reserves for devices, whatever their extension.
const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// What is wrong with file or folder name `name` on Windows, if anything.
pub fn bad_name(name: &str) -> Option<CommitProblem> {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    if (3..=4).contains(&stem.len()) && RESERVED.contains(&stem.to_ascii_uppercase().as_str()) {
        return Some(CommitProblem::ReservedName {
            name: name.to_owned(),
        });
    }
    if name
        .chars()
        .any(|character| character as u32 <= 31 || "<>:\"\\|?*".contains(character))
    {
        return Some(CommitProblem::InvalidCharacters {
            name: name.to_owned(),
        });
    }
    None
}

/// Whether `content` separates its lines with CRLF, judging by its first line break.
fn uses_crlf(content: &[u8]) -> bool {
    if vcs::diff::is_binary(content) {
        return false;
    }
    content
        .iter()
        .position(|byte| *byte == b'\n')
        .is_some_and(|end| end > 0 && content[end - 1] == b'\r')
}

/// The value configuration key `key` has in `repo`, as Git reads it.
fn config(repo: &vcs::Repo, key: &str) -> Option<String> {
    repo.gix()
        .config_snapshot()
        .string(key)
        .map(|value| value.to_string())
}

/// Of `paths`, those whose `text` or `crlf` attribute is left unspecified, which Git keeps
/// with the line separators they have.
fn without_line_attributes(repo: &vcs::Repo, paths: &[String]) -> Result<Vec<String>> {
    let mut listed = Vec::new();
    for path in paths {
        listed.extend_from_slice(path.as_bytes());
        listed.push(0);
    }
    let output = run_checked(
        &GitCommand::new(repo.root())
            .args(["check-attr", "-z", "--stdin", "text", "crlf"])
            .stdin(listed),
        repo.name(),
        &Console::default(),
    )?;
    let fields: Vec<&str> = output.stdout.split('\0').collect();
    let mut specified: Vec<&str> = Vec::new();
    for record in fields.chunks(3) {
        if let [path, _, value] = record
            && *value != "unspecified"
        {
            specified.push(path);
        }
    }
    Ok(paths
        .iter()
        .filter(|path| !specified.contains(&path.as_str()))
        .cloned()
        .collect())
}

/// What the user should hear about before committing `files` of `repos`, in the order the
/// questions come: line separators, the state of the repository, large files, file names.
pub fn find(
    repos: &[Arc<vcs::Repo>],
    files: &[CommittedFile],
    settings: CommitSettings,
) -> Result<Vec<CommitProblem>> {
    let mut problems = Vec::new();
    let mut touched: Vec<usize> = files.iter().map(|file| file.repo).collect();
    touched.sort_unstable();
    touched.dedup();

    if settings.warn_crlf {
        for &repo in &touched {
            let state = &repos[repo];
            let autocrlf = config(state, "core.autocrlf").unwrap_or_default();
            if autocrlf.eq_ignore_ascii_case("true") || autocrlf.eq_ignore_ascii_case("input") {
                continue;
            }
            let mut crlf = Vec::new();
            for file in files
                .iter()
                .filter(|file| file.repo == repo && !file.deleted)
            {
                let content = vcs::content::worktree_file(state.root(), &file.path)?;
                if content.is_some_and(|content| uses_crlf(&content)) {
                    crlf.push(file.path.clone());
                }
            }
            if crlf.is_empty() {
                continue;
            }
            let crlf = without_line_attributes(state, &crlf)?;
            if !crlf.is_empty() {
                problems.push(CommitProblem::Crlf { files: crlf, repo });
                break;
            }
        }
    }

    if settings.warn_detached_head {
        for &repo in &touched {
            let gix = repos[repo].gix();
            let detached = gix.head().context("HEAD can be read")?.is_detached();
            let rebasing = vcs::refs::operation(&gix) == Some(vcs::refs::Operation::Rebase);
            if rebasing && vcs::refs::is_interactive_rebase(&gix) {
                continue;
            }
            if rebasing {
                problems.push(CommitProblem::Rebasing {
                    repo: repos[repo].name().to_owned(),
                });
                break;
            }
            if detached {
                problems.push(CommitProblem::DetachedHead {
                    repo: repos[repo].name().to_owned(),
                });
                break;
            }
        }
    }

    if settings.warn_large_files {
        let limit = u64::from(settings.large_file_limit) * 1024 * 1024;
        let mut count = 0;
        let mut bytes = 0;
        for &repo in &touched {
            let state = &repos[repo];
            if config(state, "lfs.repositoryformatversion").is_some() {
                continue;
            }
            for file in files
                .iter()
                .filter(|file| file.repo == repo && !file.deleted)
            {
                let full = state.root().join(&file.path);
                let Ok(metadata) = std::fs::metadata(&full) else {
                    continue;
                };
                if metadata.is_file() && metadata.len() > limit {
                    count += 1;
                    bytes += metadata.len();
                }
            }
        }
        if count > 0 {
            problems.push(CommitProblem::LargeFiles { count, bytes });
        }
    }

    if settings.warn_bad_file_names && !cfg!(windows) {
        let found = files
            .iter()
            .filter(|file| file.new_name && !file.deleted)
            .flat_map(|file| file.path.split('/'))
            .find_map(bad_name);
        problems.extend(found);
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_names_windows_does_not_allow() {
        assert!(matches!(
            bad_name("con"),
            Some(CommitProblem::ReservedName { .. })
        ));
        assert!(matches!(
            bad_name("Aux.txt"),
            Some(CommitProblem::ReservedName { .. })
        ));
        assert!(
            bad_name("COM7.tar.gz").is_none(),
            "only the last extension goes"
        );
        assert!(matches!(
            bad_name("lpt1.rs"),
            Some(CommitProblem::ReservedName { .. })
        ));
        assert_eq!(bad_name("console.log"), None);
        assert_eq!(bad_name("com10"), None);
        assert!(matches!(
            bad_name("what?.md"),
            Some(CommitProblem::InvalidCharacters { .. })
        ));
        assert!(matches!(
            bad_name("tab\there"),
            Some(CommitProblem::InvalidCharacters { .. })
        ));
        assert_eq!(bad_name("plain-name_1.txt"), None);
    }

    #[test]
    fn tells_crlf_files_by_their_first_line_break() {
        assert!(uses_crlf(b"one\r\ntwo\n"));
        assert!(!uses_crlf(b"one\ntwo\r\n"));
        assert!(!uses_crlf(b"no line break"));
        assert!(!uses_crlf(b"\0binary\r\n"));
    }
}
