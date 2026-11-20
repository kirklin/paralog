mod support;

use std::os::unix::fs::PermissionsExt as _;

use support::TestRepo;
use vcs::Repo;
use vcs::command::Console;
use vcs::commit::{self, CommitFile, CommitOptions};

/// Keeps the configuration of the machine running the tests out of the commands.
fn hermetic() {
    vcs::command::set_environment(vec![
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
    ]);
}

fn options(message: &str) -> CommitOptions {
    CommitOptions {
        message: message.to_owned(),
        ..Default::default()
    }
}

fn worktree(path: &str) -> CommitFile {
    CommitFile::Worktree {
        path: path.to_owned(),
        old_path: None,
    }
}

fn scratch_folders_left(repo: &TestRepo) -> usize {
    std::fs::read_dir(repo.file(".git"))
        .unwrap()
        .filter(|entry| {
            entry
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("paralog-commit-")
        })
        .count()
}

#[test]
fn commits_only_the_chosen_files_and_keeps_what_else_is_staged() {
    hermetic();
    let repo = TestRepo::new();
    repo.write("chosen.txt", "one\n");
    repo.write("staged.txt", "one\n");
    repo.write("removed.txt", "one\n");
    repo.write("left.txt", "one\n");
    repo.commit("first");
    repo.write("chosen.txt", "one\ntwo\n");
    repo.write("staged.txt", "one\nstaged\n");
    repo.git(&["add", "staged.txt"]);
    std::fs::remove_file(repo.file("removed.txt")).unwrap();
    repo.write("new.txt", "new\n");
    repo.write("left.txt", "one\nleft out\n");

    let opened = Repo::open(repo.path()).unwrap();
    let console = Console::default();
    let id = commit::commit(
        &opened,
        &[
            worktree("chosen.txt"),
            worktree("removed.txt"),
            worktree("new.txt"),
        ],
        &options("feat: pick files"),
        &console,
    )
    .unwrap();

    assert_eq!(id.to_string(), repo.git(&["rev-parse", "HEAD"]));
    assert_eq!(
        repo.git(&["show", "--name-status", "--format=", "HEAD"]),
        "M\tchosen.txt\nA\tnew.txt\nD\tremoved.txt"
    );
    assert_eq!(repo.git(&["log", "-1", "--format=%s"]), "feat: pick files");
    assert_eq!(
        repo.git(&["status", "--porcelain"]),
        " M left.txt\nM  staged.txt"
    );
    assert_eq!(scratch_folders_left(&repo), 0);
    assert!(!console.is_empty());
}

#[test]
fn commits_part_of_a_file_and_leaves_the_rest_in_the_working_tree() {
    hermetic();
    let repo = TestRepo::new();
    repo.write("list.txt", "a\nb\nc\nd\ne\nf\ng\nh\n");
    repo.write("run.sh", "echo one\n");
    repo.commit("first");
    repo.write("list.txt", "A\nb\nc\nd\ne\nf\ng\nH\n");
    repo.write("run.sh", "echo one\necho two\n");

    let opened = Repo::open(repo.path()).unwrap();
    commit::commit(
        &opened,
        &[
            CommitFile::Content {
                path: "list.txt".into(),
                old_path: None,
                content: b"A\nb\nc\nd\ne\nf\ng\nh\n".to_vec(),
                executable: false,
            },
            CommitFile::Content {
                path: "run.sh".into(),
                old_path: None,
                content: b"echo one\necho two\n".to_vec(),
                executable: true,
            },
        ],
        &options("fix: first line only"),
        &Console::default(),
    )
    .unwrap();

    assert_eq!(
        repo.git(&["show", "HEAD:list.txt"]),
        "A\nb\nc\nd\ne\nf\ng\nh"
    );
    assert_eq!(
        std::fs::read_to_string(repo.file("list.txt")).unwrap(),
        "A\nb\nc\nd\ne\nf\ng\nH\n"
    );
    assert!(
        repo.git(&["ls-tree", "HEAD", "run.sh"])
            .starts_with("100755 ")
    );
    assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "");
    assert_eq!(repo.git(&["diff", "--name-only"]), "list.txt\nrun.sh");
    assert_eq!(
        repo.git(&["diff", "--unified=0", "--format=", "list.txt"])
            .lines()
            .filter(|line| line.starts_with(['+', '-'])
                && !line.starts_with("+++")
                && !line.starts_with("---"))
            .collect::<Vec<_>>(),
        ["-h", "+H"]
    );
}

#[test]
fn renames_amends_and_records_the_author_and_sign_off() {
    hermetic();
    let repo = TestRepo::new();
    repo.write("old.txt", "same content\nacross the rename\n");
    repo.commit("first");
    let first = repo.git(&["rev-parse", "HEAD"]);
    repo.write("second.txt", "two\n");
    repo.commit("second");
    repo.git(&["mv", "old.txt", "new.txt"]);
    repo.write("extra.txt", "extra\n");

    let opened = Repo::open(repo.path()).unwrap();
    commit::commit(
        &opened,
        &[
            CommitFile::Worktree {
                path: "new.txt".into(),
                old_path: Some("old.txt".into()),
            },
            worktree("extra.txt"),
        ],
        &CommitOptions {
            message: "refactor: rename the file\n\nAnd add another one.".into(),
            amend: true,
            sign_off: true,
            skip_hooks: false,
            author: Some("Zhang San <zhangsan@example.com>".into()),
        },
        &Console::default(),
    )
    .unwrap();

    assert_eq!(repo.git(&["rev-parse", "HEAD~1"]), first);
    assert_eq!(
        repo.git(&["show", "-M", "--name-status", "--format=", "HEAD"]),
        "A\textra.txt\nR100\told.txt\tnew.txt\nA\tsecond.txt"
    );
    assert_eq!(
        repo.git(&["log", "-1", "--format=%an <%ae>|%cn"]),
        "Zhang San <zhangsan@example.com>|Kirk"
    );
    assert_eq!(
        repo.git(&["log", "-1", "--format=%B"]),
        "refactor: rename the file\n\nAnd add another one.\n\nSigned-off-by: Kirk <kirk@example.com>"
    );
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

#[test]
fn hooks_can_stop_a_commit_unless_they_are_skipped() {
    hermetic();
    let repo = TestRepo::new();
    repo.write("README.md", "one\n");
    repo.commit("first");
    let before = repo.git(&["rev-parse", "HEAD"]);
    let hook = repo.file(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(
        &hook,
        "#!/bin/sh\necho 'lint failed: trailing spaces' >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    repo.write("README.md", "one\ntwo  \n");

    let opened = Repo::open(repo.path()).unwrap();
    let error = commit::commit(
        &opened,
        &[worktree("README.md")],
        &options("docs: add a line"),
        &Console::default(),
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("lint failed: trailing spaces"));
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), before);
    assert_eq!(scratch_folders_left(&repo), 0);

    commit::commit(
        &opened,
        &[worktree("README.md")],
        &CommitOptions {
            skip_hooks: true,
            ..options("docs: add a line")
        },
        &Console::default(),
    )
    .unwrap();
    assert_eq!(repo.git(&["log", "-1", "--format=%s"]), "docs: add a line");
}

#[test]
fn makes_the_first_commit_of_a_new_repository() {
    hermetic();
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.write("b.txt", "b\n");
    let opened = Repo::open(repo.path()).unwrap();
    commit::commit(
        &opened,
        &[worktree("a.txt")],
        &options("chore: start"),
        &Console::default(),
    )
    .unwrap();
    assert_eq!(repo.git(&["ls-files"]), "a.txt");
    assert_eq!(repo.git(&["status", "--porcelain"]), "?? b.txt");
}

#[test]
fn an_empty_message_is_refused_before_anything_runs() {
    hermetic();
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    let opened = Repo::open(repo.path()).unwrap();
    let console = Console::default();
    assert!(commit::commit(&opened, &[worktree("a.txt")], &options("  \n"), &console).is_err());
    assert!(console.is_empty());
}
