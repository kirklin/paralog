use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use vcs::ObjectId;

use super::{RebaseAction, RebaseStep};

/// The folder for the files of the rebase the app runs, inside the repository's git folder.
pub fn work_dir(git_dir: &Path) -> PathBuf {
    git_dir.join("paralog-rebase")
}

/// Quotes `text` for the shell git runs editors and `exec` steps with.
pub fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Git's list of rebase steps, oldest first, and the messages its `exec` steps read.
#[derive(Debug, PartialEq, Eq)]
pub struct Todo {
    pub text: String,
    pub messages: Vec<(PathBuf, String)>,
}

/// Turns `steps`, oldest first, into git's list of steps. A commit that ends with a new
/// message, by a reword or by commits squashed into it, gets an `exec` step after the last
/// commit joining it that amends the message from a file in `dir`.
pub fn todo(steps: &[RebaseStep], dir: &Path) -> Todo {
    let mut text = String::new();
    let mut messages = Vec::new();
    let mut pending: Option<PathBuf> = None;
    let amend = |text: &mut String, file: &Path| {
        writeln!(
            text,
            "exec git commit --amend --only --no-verify --allow-empty -F {}",
            shell_quote(&file.to_string_lossy())
        )
        .expect("writing to a string succeeds");
    };
    for step in steps {
        let starts_group = !step.action.joins() && step.action != RebaseAction::Drop;
        if starts_group && let Some(file) = pending.take() {
            amend(&mut text, &file);
        }
        writeln!(text, "{} {}", step.action.keyword(), step.commit)
            .expect("writing to a string succeeds");
        if starts_group && let Some(message) = &step.message {
            let file = dir.join(format!("message-{}", messages.len() + 1));
            messages.push((file.clone(), message.clone()));
            pending = Some(file);
        }
    }
    if let Some(file) = pending {
        amend(&mut text, &file);
    }
    Todo { text, messages }
}

/// Writes the files of `todo` into `dir`, replacing what an earlier rebase left there, and
/// returns the path of the list of steps.
pub fn write(todo: &Todo, dir: &Path) -> Result<PathBuf> {
    if dir.exists() {
        std::fs::remove_dir_all(dir)
            .with_context(|| format!("{} can be cleared", dir.display()))?;
    }
    std::fs::create_dir_all(dir).with_context(|| format!("{} can be made", dir.display()))?;
    for (file, message) in &todo.messages {
        std::fs::write(file, message)
            .with_context(|| format!("{} can be written", file.display()))?;
    }
    let path = dir.join("todo");
    std::fs::write(&path, &todo.text)
        .with_context(|| format!("{} can be written", path.display()))?;
    Ok(path)
}

/// The steps that keep every commit from `base` up to `head`, oldest first, following
/// first parents; `None` when `base` is not among them.
pub fn linear_range(
    head: ObjectId,
    base: ObjectId,
    parent_of: impl Fn(ObjectId) -> Result<Option<ObjectId>>,
) -> Result<Option<Vec<ObjectId>>> {
    let mut commits = vec![head];
    let mut current = head;
    while current != base {
        match parent_of(current)? {
            Some(parent) => {
                commits.push(parent);
                current = parent;
            }
            None => return Ok(None),
        }
    }
    commits.reverse();
    Ok(Some(commits))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(byte: u8) -> ObjectId {
        ObjectId::from_bytes_or_panic(&[byte; 20])
    }

    fn step(byte: u8, action: RebaseAction, message: Option<&str>) -> RebaseStep {
        RebaseStep {
            commit: id(byte),
            action,
            message: message.map(str::to_owned),
        }
    }

    #[test]
    fn new_messages_are_amended_after_the_commits_joining_them() {
        let dir = Path::new("/repo/.git/paralog-rebase");
        let todo = todo(
            &[
                step(
                    1,
                    RebaseAction::Pick,
                    Some("feat: one and two\n\nboth halves"),
                ),
                step(2, RebaseAction::Squash, None),
                step(3, RebaseAction::Drop, None),
                step(4, RebaseAction::Fixup, None),
                step(5, RebaseAction::Reword, Some("fix: it's right")),
                step(6, RebaseAction::Edit, None),
            ],
            dir,
        );
        let hash = |byte: u8| id(byte).to_string();
        assert_eq!(
            todo.text,
            format!(
                "pick {}\nfixup {}\ndrop {}\nfixup {}\n\
                 exec git commit --amend --only --no-verify --allow-empty -F '/repo/.git/paralog-rebase/message-1'\n\
                 pick {}\n\
                 exec git commit --amend --only --no-verify --allow-empty -F '/repo/.git/paralog-rebase/message-2'\n\
                 edit {}\n",
                hash(1),
                hash(2),
                hash(3),
                hash(4),
                hash(5),
                hash(6)
            )
        );
        assert_eq!(
            todo.messages,
            [
                (
                    dir.join("message-1"),
                    "feat: one and two\n\nboth halves".to_owned()
                ),
                (dir.join("message-2"), "fix: it's right".to_owned()),
            ]
        );
    }

    #[test]
    fn quotes_paths_for_the_shell() {
        assert_eq!(shell_quote("/a b/it's"), r"'/a b/it'\''s'");
    }

    #[test]
    fn walks_first_parents_down_to_the_base() {
        let parent = |commit: ObjectId| -> Result<Option<ObjectId>> {
            let byte = commit.as_bytes()[0];
            Ok((byte > 1).then(|| id(byte - 1)))
        };
        assert_eq!(
            linear_range(id(4), id(2), parent).unwrap(),
            Some(vec![id(2), id(3), id(4)])
        );
        assert_eq!(linear_range(id(4), id(9), parent).unwrap(), None);
    }
}
